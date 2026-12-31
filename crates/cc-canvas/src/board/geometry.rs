//! Shapes of board items, hit testing and selection boxes. No drawing here.
use super::{Kind, Rats, State};
use cc_geom::{cross, dist, dist_pt_seg, dist_seg_seg, in_ring, place, segments_touch};
use cc_model::*;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Above this many copper items the caller must supply `State::rats`.
const SMALL: usize = 1000;

/// `route.teardrops` stores its copper as zones from this priority on; they are not zones to the user.
const TEARDROP: u32 = 1_000_000;
pub fn is_teardrop(z: &Zone) -> bool {
    z.priority >= TEARDROP
}

/// Where an item is, to centre the view on it.
pub fn locate(b: &Board, item: &Item) -> Option<Pt> {
    match item {
        Item::Footprint(id) => b.footprints.get(id).map(|f| f.at),
        Item::Pad(id, n) => {
            let f = b.footprints.get(id)?;
            let pad = f.footprint.pads.iter().find(|q| q.number == *n)?;
            Some(to_board(f, pad.at))
        }
        Item::Track(id) => {
            let v = seg_pts(&b.tracks.get(id)?.seg);
            v.get(v.len() / 2).copied()
        }
        Item::Via(id) => b.vias.get(id).map(|v| v.at),
        Item::Zone(id) => b.zones.get(id)?.outline.first().copied(),
        Item::BoardShape(id) => match &b.drawings.get(id)?.kind {
            DrawingKind::Text { at, .. } => Some(*at),
            k => lines(k).first()?.first().copied(),
        },
        Item::Net(n) => b.footprints.values().find_map(|f| {
            let pad = f
                .footprint
                .pads
                .iter()
                .find(|q| f.nets.get(&q.number) == Some(n))?;
            Some(to_board(f, pad.at))
        }),
        _ => None,
    }
}
/// The nearest place an end of a dimension sticks to: a pad, hole, via, part or corner of the board.
pub(super) fn spot_near(b: &Board, p: Pt, tol: f64) -> Option<Pt> {
    let parts = b.footprints.values().flat_map(|f| {
        let pads = f.footprint.pads.iter().map(|q| to_board(f, q.at));
        pads.chain([f.at])
    });
    let corners = b.outline.iter().filter_map(|d| match &d.kind {
        DrawingKind::Seg(Seg::Line { a, .. } | Seg::Arc { a, .. }) => Some(*a),
        _ => None,
    });
    let all = parts.chain(b.vias.values().map(|v| v.at)).chain(corners);
    all.map(|q| (dist(p, q), q))
        .filter(|x| x.0 <= tol)
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|x| x.1)
}
/// The 45° segment first, then the straight one, or the other way round.
pub(super) fn path45(a: Pt, b: Pt, straight: bool) -> Vec<Pt> {
    let (dx, dy) = (b.x.0 - a.x.0, b.y.0 - a.y.0);
    let m = dx.abs().min(dy.abs());
    let d = Pt::new(dx.signum() * m, dy.signum() * m);
    let mut v = vec![a, if straight { b - d } else { a + d }, b];
    v.dedup();
    v
}
pub(super) fn flip(l: LayerId, back: bool) -> LayerId {
    match (back, l) {
        (true, F_CU) => B_CU,
        (true, B_CU) => F_CU,
        (true, F_SILK) => B_SILK,
        (true, B_SILK) => F_SILK,
        (true, F_MASK) => B_MASK,
        (true, B_MASK) => F_MASK,
        _ => l,
    }
}
pub(super) fn on_layer(f: &Placed, pad: &Pad, l: LayerId) -> bool {
    pad.drill.is_some() || pad.layers.iter().any(|&x| flip(x, f.back) == l)
}
pub(super) fn to_board(f: &Placed, q: Pt) -> Pt {
    place(q, f.at, f.rot, f.back)
}
/// Rounded rectangle; circle and oval are the case with the largest radius.
pub(super) fn ring(size: Pt, radius: i64) -> Vec<Pt> {
    let (w, h) = (size.x.0 as f64 / 2.0, size.y.0 as f64 / 2.0);
    let rad = (radius as f64).clamp(0.0, w.min(h).max(0.0));
    let steps = if rad > 0.0 { 6 } else { 0 };
    let mut v = Vec::new();
    for (i, (sx, sy)) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
        .into_iter()
        .enumerate()
    {
        for k in 0..=steps {
            let a = (i as f64 + f64::from(k) / 6.0) * std::f64::consts::FRAC_PI_2;
            v.push(Pt::new(
                (sx * (w - rad) + rad * a.cos()).round() as i64,
                (sy * (h - rad) + rad * a.sin()).round() as i64,
            ));
        }
    }
    v.dedup();
    v
}
/// Text angle on the board; a half turn is added where it would be upside down, as in the Gerber output.
pub(super) fn text_rot(f: &Placed, rot: Angle) -> i32 {
    let turn = i64::from(rot.0) * if f.back { -1 } else { 1 };
    let r = (i64::from(f.rot.0) + turn).rem_euclid(360_000) as i32;
    if (90_001..=270_000).contains(&r) {
        r - 180_000
    } else {
        r
    }
}
pub(super) fn pad_ring(f: &Placed, pad: &Pad) -> Vec<Pt> {
    let v = match &pad.shape {
        PadShape::Rect => ring(pad.size, 0),
        PadShape::RoundRect { radius } => ring(pad.size, radius.0),
        PadShape::Round | PadShape::Oval => ring(pad.size, i64::MAX),
        PadShape::Polygon(v) => v.clone(),
    };
    v.into_iter()
        .map(|q| to_board(f, place(q, pad.at, pad.rot, false)))
        .collect()
}
/// The segment as points; an arc in 24 steps.
pub fn seg_pts(s: &Seg) -> Vec<Pt> {
    let (a, m, b) = match *s {
        Seg::Line { a, b } => return vec![a, b],
        Seg::Arc { a, mid, b } => (a, mid, b),
    };
    let f = |q: Pt| ((q.x.0 - a.x.0) as f64, (q.y.0 - a.y.0) as f64);
    let ((mx, my), (bx, by)) = (f(m), f(b));
    let det = 2.0 * (mx * by - my * bx);
    if det == 0.0 {
        return vec![a, m, b];
    }
    let (m2, b2) = (mx * mx + my * my, bx * bx + by * by);
    let (cx, cy) = ((by * m2 - my * b2) / det, (mx * b2 - bx * m2) / det);
    let (rad, start) = (cx.hypot(cy), (-cy).atan2(-cx));
    let tau = std::f64::consts::TAU;
    let mut sweep = ((by - cy).atan2(bx - cx) - start).rem_euclid(tau);
    if det < 0.0 {
        sweep -= tau;
    }
    (0..=24)
        .map(|i| match i {
            0 => a,
            24 => b,
            _ => {
                let t = start + sweep * f64::from(i) / 24.0;
                a + Pt::new(
                    (cx + rad * t.cos()).round() as i64,
                    (cy + rad * t.sin()).round() as i64,
                )
            }
        })
        .collect()
}
/// The drawing's lines; empty for text.
pub(super) fn lines(k: &DrawingKind) -> Vec<Vec<Pt>> {
    let close = |v: &Vec<Pt>| v.iter().chain(v.first()).copied().collect::<Vec<_>>();
    match k {
        DrawingKind::Seg(s) => vec![seg_pts(s)],
        DrawingKind::Circle { c, r } => {
            let v = ring(Pt::new(r.0 * 2, r.0 * 2), r.0);
            vec![close(&v.into_iter().map(|q| q + *c).collect())]
        }
        DrawingKind::Poly(p) => std::iter::once(&p.outer)
            .chain(&p.holes)
            .map(close)
            .collect(),
        DrawingKind::Text { .. } => Vec::new(),
    }
}
pub(super) fn bounds(pts: impl IntoIterator<Item = Pt>) -> Option<(Pt, Pt)> {
    pts.into_iter().fold(None, |acc, q| {
        let (lo, hi) = acc.unwrap_or((q, q));
        Some((
            Pt {
                x: lo.x.min(q.x),
                y: lo.y.min(q.y),
            },
            Pt {
                x: hi.x.max(q.x),
                y: hi.y.max(q.y),
            },
        ))
    })
}
pub(super) fn fp_bounds(f: &Placed) -> (Pt, Pt) {
    let pads = f.footprint.pads.iter().flat_map(|q| pad_ring(f, q));
    let art = f
        .footprint
        .drawings
        .iter()
        .flat_map(|d| lines(&d.kind).concat())
        .map(|q| to_board(f, q));
    bounds(pads.chain(art)).unwrap_or((f.at, f.at))
}
pub(super) fn extent(b: &Board) -> Option<(Pt, Pt)> {
    let edge = b.outline.iter().flat_map(|d| lines(&d.kind).concat());
    let fps = b.footprints.values().flat_map(|f| {
        let (lo, hi) = fp_bounds(f);
        [lo, hi]
    });
    let tracks = b.tracks.values().flat_map(|t| seg_pts(&t.seg));
    bounds(edge.chain(fps).chain(tracks))
}
pub(super) fn near_path(p: Pt, v: &[Pt], d: f64) -> bool {
    v.windows(2).any(|w| dist_pt_seg(p, w[0], w[1]) <= d)
}
pub(super) fn in_pad(p: Pt, r: &[Pt], tol: f64) -> bool {
    in_ring(p, r) || (0..r.len()).any(|i| dist_pt_seg(p, r[i], r[(i + 1) % r.len()]) <= tol)
}
/// Is `p` too far from the pad to touch it? Cheap, before the exact test.
fn far(f: &Placed, pad: &Pad, p: Pt, tol: f64) -> bool {
    !matches!(pad.shape, PadShape::Polygon(_))
        && dist(to_board(f, pad.at), p) > dist(pad.size, Pt::default()) / 2.0 + tol + 2.0
}
/// Is `p` within `reach` of the segment?
fn near_seg(p: Pt, s: &Seg, reach: f64) -> bool {
    match s {
        Seg::Line { a, b } => dist_pt_seg(p, *a, *b) <= reach,
        Seg::Arc { .. } => near_path(p, &seg_pts(s), reach),
    }
}
/// Copper on the layer: its connection point and net.
pub(super) fn copper_at(b: &Board, p: Pt, l: LayerId, tol: f64) -> Option<(Pt, Option<NetName>)> {
    for f in b.footprints.values() {
        for pad in f.footprint.pads.iter().filter(|q| on_layer(f, q, l)) {
            if !far(f, pad, p, tol) && in_pad(p, &pad_ring(f, pad), tol) {
                return Some((to_board(f, pad.at), f.nets.get(&pad.number).cloned()));
            }
        }
    }
    if let Some(v) = b
        .vias
        .values()
        .find(|v| spans(v, l) && dist(v.at, p) <= v.size.0 as f64 / 2.0 + tol)
    {
        return Some((v.at, v.net.clone()));
    }
    b.tracks.values().filter(|t| t.layer == l).find_map(|t| {
        let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = &t.seg;
        let end = [a, b]
            .into_iter()
            .find(|q| dist(p, **q) <= t.width.0 as f64 / 2.0 + tol);
        end.map(|q| (*q, t.net.clone()))
    })
}
/// Like `copper_at`, but also anywhere along a track: the place on it that is closest to `on`.
pub(super) fn touch_at(
    b: &Board,
    p: Pt,
    l: LayerId,
    tol: f64,
    on: Pt,
) -> Option<(Pt, Option<NetName>)> {
    copper_at(b, p, l, tol).or_else(|| {
        let own = b.tracks.values().filter(|t| t.layer == l);
        own.filter(|t| near_seg(p, &t.seg, t.width.0 as f64 / 2.0 + tol))
            .find_map(|t| {
                let Seg::Line { a, b } = t.seg else {
                    return None;
                };
                let (dx, dy) = ((b.x.0 - a.x.0) as f64, (b.y.0 - a.y.0) as f64);
                let along = (on.x.0 - a.x.0) as f64 * dx + (on.y.0 - a.y.0) as f64 * dy;
                let k = (along / (dx * dx + dy * dy).max(1.0)).clamp(0.0, 1.0);
                let q = a + Pt::new((dx * k).round() as i64, (dy * k).round() as i64);
                Some((q, t.net.clone()))
            })
    })
}
/// The net under the pointer, on the active layer first.
pub(super) fn net_at(b: &Board, p: Pt, tol: f64, s: &State) -> Option<NetName> {
    if let Some((_, Some(n))) = copper_at(b, p, s.active, 0.0) {
        return Some(n);
    }
    match hit(b, p, tol, s)? {
        Item::Track(id) => b.tracks.get(&id)?.net.clone(),
        Item::Via(id) => b.vias.get(&id)?.net.clone(),
        Item::Footprint(id) => {
            let f = b.footprints.get(&id)?;
            let pad = f.footprint.pads.iter().find(|q| {
                shown(f, q, s) && !far(f, q, p, 0.0) && in_pad(p, &pad_ring(f, q), 0.0)
            })?;
            f.nets.get(&pad.number).cloned()
        }
        _ => None,
    }
}
pub(super) fn closed(v: &[Pt]) -> Vec<Pt> {
    v.iter().chain(v.first()).copied().collect()
}
pub(super) fn spans(v: &Via, l: LayerId) -> bool {
    v.from.min(v.to) <= l && l <= v.from.max(v.to)
}
fn shown(f: &Placed, q: &Pad, s: &State) -> bool {
    let cu = |l: &LayerId| l.0 <= B_CU.0 && s.shows(*l);
    if q.drill.is_some() {
        return s.shows(s.active) || cu(&F_CU) || cu(&B_CU);
    }
    q.layers.iter().any(|&l| cu(&flip(l, f.back)))
}
/// The outline of a drawing for hit tests; a text gives the middle line of its letters.
fn trace(k: &DrawingKind) -> (Vec<Vec<Pt>>, i64) {
    match k {
        DrawingKind::Text {
            at,
            text,
            height,
            rot,
        } => {
            let half = (text.chars().count() as i64 * 6 - 2) * height.0 / 12;
            let end = |x| place(Pt::new(x, 0), *at, *rot, false);
            (vec![vec![end(-half), end(half)]], height.0 / 2)
        }
        _ => (lines(k), 0),
    }
}
/// The item under the pointer, small ones first.
pub(super) fn hit(b: &Board, p: Pt, tol: f64, s: &State) -> Option<Item> {
    let on = |k| !s.skip.contains(&k);
    if on(Kind::Part) {
        let pad = b.footprints.iter().find(|(_, f)| {
            f.footprint
                .pads
                .iter()
                .any(|q| shown(f, q, s) && !far(f, q, p, 0.0) && in_pad(p, &pad_ring(f, q), 0.0))
        });
        if let Some((id, _)) = pad {
            return Some(Item::Footprint(*id));
        }
    }
    if on(Kind::Via) {
        let via = b
            .vias
            .iter()
            .find(|(_, v)| dist(v.at, p) <= v.size.0 as f64 / 2.0 + tol);
        if let Some((id, _)) = via {
            return Some(Item::Via(*id));
        }
    }
    if on(Kind::Track) {
        let track = b
            .tracks
            .iter()
            .filter(|(_, t)| s.shows(t.layer) && near_seg(p, &t.seg, t.width.0 as f64 / 2.0 + tol))
            .min_by_key(|(_, t)| t.layer != s.active);
        if let Some((id, _)) = track {
            return Some(Item::Track(*id));
        }
    }
    // The lines of a dimension start on what it measures, so they come after everything else.
    let shape = |last: bool| {
        let own = |id: &ShapeId| b.dimensions.iter().any(|m| m.drawings.contains(id));
        let mut all = b.drawings.iter().filter(|_| on(Kind::Text));
        let hit = all.find(|(id, d)| {
            let (v, r) = trace(&d.kind);
            let reach = (d.width.0 / 2).max(r) as f64 + tol;
            s.shows(d.layer) && v.iter().any(|v| near_path(p, v, reach)) && own(id) == last
        });
        hit.map(|(id, _)| Item::BoardShape(*id))
    };
    if let Some(i) = shape(false) {
        return Some(i);
    }
    if on(Kind::Zone) {
        let zone = b.zones.iter().find(|(_, z)| {
            !is_teardrop(z)
                && z.layers.iter().any(|l| s.shows(*l))
                && near_path(p, &closed(&z.outline), tol)
        });
        if let Some((id, _)) = zone {
            return Some(Item::Zone(*id));
        }
    }
    b.footprints
        .iter()
        .filter(|_| on(Kind::Part))
        .map(|(id, f)| (id, fp_bounds(f)))
        .filter(|(_, (lo, hi))| p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y)
        .min_by_key(|(_, (lo, hi))| i128::from(hi.x.0 - lo.x.0) * i128::from(hi.y.0 - lo.y.0))
        .map(|(id, _)| Item::Footprint(*id))
        .or_else(|| shape(true))
}

/// The zone whose copper is under the pointer; the one with the highest priority on the active layer first. A click
/// selects it there, but only its edge can be dragged: elsewhere a drag draws a selection box.
pub(super) fn zone_at(b: &Board, p: Pt, s: &State) -> Option<Item> {
    let inside = b.zones.iter().filter(|(_, z)| {
        !is_teardrop(z) && z.layers.iter().any(|l| s.shows(*l)) && in_ring(p, &z.outline)
    });
    inside
        .filter(|_| !s.skip.contains(&Kind::Zone))
        .max_by_key(|(_, z)| (z.layers.contains(&s.active), z.priority))
        .map(|(id, _)| Item::Zone(*id))
}
/// Every item the filter and the visible layers allow. With a box: the ones inside it, or with `touch` also the
/// ones it crosses.
pub fn items_in(b: &Board, s: &State, area: Option<(Pt, Pt)>, touch: bool) -> Vec<Item> {
    let on = |k| !s.skip.contains(&k);
    let inside =
        |q: Pt, (lo, hi): (Pt, Pt)| (lo.x..=hi.x).contains(&q.x) && (lo.y..=hi.y).contains(&q.y);
    let ok = |v: &[Pt]| {
        let Some(r) = area else { return true };
        if !touch {
            return !v.is_empty() && v.iter().all(|q| inside(*q, r));
        }
        let (lo, hi) = r;
        let ring = [lo, Pt { x: hi.x, y: lo.y }, hi, Pt { x: lo.x, y: hi.y }];
        v.iter().any(|q| inside(*q, r))
            || v.windows(2)
                .any(|w| (0..4).any(|i| segments_touch(w[0], w[1], ring[i], ring[(i + 1) % 4])))
    };
    let mut out = Vec::new();
    if on(Kind::Part) {
        let part = |f: &Placed| {
            let (lo, hi) = fp_bounds(f);
            let picked = area.is_none_or(|(a, z)| {
                if touch {
                    lo.x <= z.x && hi.x >= a.x && lo.y <= z.y && hi.y >= a.y
                } else {
                    inside(lo, (a, z)) && inside(hi, (a, z))
                }
            });
            picked && f.footprint.pads.iter().any(|q| shown(f, q, s))
        };
        let hits = b.footprints.iter().filter(|(_, f)| part(f));
        out.extend(hits.map(|(id, _)| Item::Footprint(*id)));
    }
    if on(Kind::Track) {
        let hits = b
            .tracks
            .iter()
            .filter(|(_, t)| s.shows(t.layer) && ok(&seg_pts(&t.seg)));
        out.extend(hits.map(|(id, _)| Item::Track(*id)));
    }
    if on(Kind::Via) {
        let hits = b.vias.iter().filter(|(_, v)| ok(&[v.at]));
        out.extend(hits.map(|(id, _)| Item::Via(*id)));
    }
    if on(Kind::Zone) {
        let hits = b.zones.iter().filter(|(_, z)| {
            !is_teardrop(z) && z.layers.iter().any(|l| s.shows(*l)) && ok(&closed(&z.outline))
        });
        out.extend(hits.map(|(id, _)| Item::Zone(*id)));
    }
    if on(Kind::Text) {
        let hits = b
            .drawings
            .iter()
            .filter(|(_, d)| s.shows(d.layer) && ok(&trace(&d.kind).0.concat()));
        out.extend(hits.map(|(id, _)| Item::BoardShape(*id)));
    }
    out
}

/// Length along the segment.
pub fn seg_length(s: &Seg) -> f64 {
    match *s {
        Seg::Line { a, b } => dist(a, b),
        Seg::Arc { a, mid, b } => {
            let rel = |p: Pt| ((p.x.0 - mid.x.0) as f64, (p.y.0 - mid.y.0) as f64);
            let ((ax, ay), (bx, by)) = (rel(a), rel(b));
            // The angle at `mid` is half of the arc that is not drawn.
            let rest =
                std::f64::consts::PI - (cross(mid, a, b).abs() as f64).atan2(ax * bx + ay * by);
            dist(a, b) * if rest < 1e-9 { 1.0 } else { rest / rest.sin() }
        }
    }
}
pub fn path_length(v: &[Pt]) -> f64 {
    v.windows(2).map(|w| dist(w[0], w[1])).sum()
}

/// The copper at a point as a core line and a radius; a pad is a closed ring with radius 0.
fn copper_core(b: &Board, p: Pt, s: &State) -> Option<(Vec<Pt>, f64)> {
    let pads = b.footprints.values().flat_map(|f| {
        let on = f.footprint.pads.iter().filter(|q| shown(f, q, s));
        on.filter(|q| !far(f, q, p, 0.0)).map(|q| pad_ring(f, q))
    });
    if let Some(r) = pads.into_iter().find(|r| in_pad(p, r, 0.0)) {
        return Some((closed(&r), 0.0));
    }
    let via = |v: &&Via| dist(v.at, p) <= v.size.0 as f64 / 2.0;
    if let Some(v) = b.vias.values().find(via) {
        return Some((vec![v.at, v.at], v.size.0 as f64 / 2.0));
    }
    let on = |t: &&Track| s.shows(t.layer) && near_seg(p, &t.seg, t.width.0 as f64 / 2.0);
    let t = b
        .tracks
        .values()
        .filter(on)
        .min_by_key(|t| t.layer != s.active)?;
    Some((seg_pts(&t.seg), t.width.0 as f64 / 2.0))
}
/// The space between the copper at `p` and the copper at `q`, seen from above.
pub(super) fn gap(b: &Board, p: Pt, q: Pt, s: &State) -> Option<f64> {
    let ((v, r), (w, t)) = (copper_core(b, p, s)?, copper_core(b, q, s)?);
    // One inside the other: a ring has radius 0.
    if (r == 0.0 && in_ring(w[0], &v)) || (t == 0.0 && in_ring(v[0], &w)) {
        return Some(0.0);
    }
    let pairs = v.windows(2).flat_map(|a| {
        w.windows(2)
            .map(move |c| dist_seg_seg(a[0], a[1], c[0], c[1]))
    });
    Some((pairs.fold(f64::INFINITY, f64::min) - r - t).max(0.0))
}

fn shift(p: &mut Pt, by: Pt) {
    *p = *p + by;
}
fn shift_seg(s: &mut Seg, by: Pt) {
    match s {
        Seg::Line { a, b } => [a, b].into_iter().for_each(|p| shift(p, by)),
        Seg::Arc { a, mid, b } => [a, mid, b].into_iter().for_each(|p| shift(p, by)),
    }
}
/// A board with only `items`, moved by `by`: what a drag shows until it is dropped.
pub(super) fn moved(b: &Board, items: &[Item], by: Pt) -> Board {
    let mut out = Board {
        layers: b.layers.clone(),
        ..Default::default()
    };
    for i in items {
        match i {
            Item::Footprint(id) => {
                if let Some(mut f) = b.footprints.get(id).cloned() {
                    shift(&mut f.at, by);
                    out.footprints.insert(*id, f);
                }
            }
            Item::Track(id) => {
                if let Some(mut t) = b.tracks.get(id).cloned() {
                    shift_seg(&mut t.seg, by);
                    out.tracks.insert(*id, t);
                }
            }
            Item::Via(id) => {
                if let Some(mut v) = b.vias.get(id).cloned() {
                    shift(&mut v.at, by);
                    out.vias.insert(*id, v);
                }
            }
            Item::Zone(id) => {
                if let Some(z) = b.zones.get(id) {
                    // Without its fill: that is poured again after the move.
                    let zone = Zone {
                        outline: z.outline.iter().map(|q| *q + by).collect(),
                        fill: Default::default(),
                        filled_at: None,
                        net: z.net.clone(),
                        layers: z.layers.clone(),
                        ..*z
                    };
                    out.zones.insert(*id, zone);
                }
            }
            Item::BoardShape(id) => {
                if let Some(mut d) = b.drawings.get(id).cloned() {
                    match &mut d.kind {
                        DrawingKind::Seg(s) => shift_seg(s, by),
                        DrawingKind::Circle { c, .. } => shift(c, by),
                        DrawingKind::Text { at, .. } => shift(at, by),
                        DrawingKind::Poly(p) => (p.outer.iter_mut())
                            .chain(p.holes.iter_mut().flatten())
                            .for_each(|q| shift(q, by)),
                    }
                    out.drawings.insert(*id, d);
                }
            }
            _ => {}
        }
    }
    out
}
/// Can the item be dragged and nudged?
pub fn movable(b: &Board, i: &Item) -> bool {
    match i {
        Item::Footprint(id) => b.footprints.get(id).is_some_and(|f| !f.locked),
        Item::Track(id) => b.tracks.get(id).is_some_and(|t| !t.locked),
        Item::Via(id) => b.vias.get(id).is_some_and(|v| !v.locked),
        Item::Zone(id) => b.zones.contains_key(id),
        Item::BoardShape(id) => b.drawings.contains_key(id),
        _ => false,
    }
}
/// The box around the board edge; the parts and tracks if there is no edge.
pub fn outline_size(b: &Board) -> Option<(Pt, Pt)> {
    bounds(b.outline.iter().flat_map(|d| lines(&d.kind).concat()))
}

pub(super) fn small(b: &Board) -> bool {
    let pads = b.footprints.values().map(|f| f.footprint.pads.len());
    let fills = b.zones.values().flat_map(|z| z.fill.values().flatten());
    let corners = fills.map(|p| p.outer.len() + p.holes.iter().map(Vec::len).sum::<usize>());
    b.tracks.len() + b.vias.len() + pads.chain(corners).sum::<usize>() <= SMALL
}
/// The ratsnest of a small board. Returns the cached result until the hash of the copper-related fields changes.
pub(super) fn rats_now(ui: &egui::Ui, id: egui::Id, b: &Board) -> Rats {
    let mut h = std::hash::DefaultHasher::new();
    for (k, f) in &b.footprints {
        (k, f.at, f.rot, f.back, &f.nets, f.footprint.pads.len()).hash(&mut h);
    }
    for (k, t) in &b.tracks {
        (k, &t.net, t.layer, seg_pts(&t.seg)).hash(&mut h);
    }
    for (k, v) in &b.vias {
        (k, &v.net, v.at).hash(&mut h);
    }
    for (k, z) in &b.zones {
        (k, &z.net, z.filled_at, z.fill.len()).hash(&mut h);
    }
    let key = h.finish();
    if let Some((k, v)) = ui.data(|d| d.get_temp::<(u64, Rats)>(id))
        && k == key
    {
        return v;
    }
    let v: Rats = Arc::new(ratsnest(b));
    ui.data_mut(|d| d.insert_temp(id, (key, v.clone())));
    v
}
/// Asks the fabrication files where the designators go, when something they depend on changed.
pub(super) fn place_labels(b: &Board, s: &mut State) {
    let mut h = std::hash::DefaultHasher::new();
    for (k, f) in &b.footprints {
        let art = (f.footprint.pads.len(), f.footprint.drawings.len());
        (k, f.at, f.rot, f.back, &f.designator, art).hash(&mut h);
    }
    let edges = b
        .drawings
        .values()
        .filter(|d| [F_SILK, B_SILK, EDGE].contains(&d.layer));
    for d in b.outline.iter().chain(edges) {
        d.layer.hash(&mut h);
        lines(&d.kind).hash(&mut h);
        if let DrawingKind::Text {
            at,
            text,
            height,
            rot,
        } = &d.kind
        {
            (at, text, height, rot).hash(&mut h);
        }
    }
    let key = h.finish();
    if s.labels.0 != key {
        let all = cc_fab::common::designators(b);
        let all = all
            .into_iter()
            .filter_map(|(id, at)| Some((id, at - b.footprints.get(&id)?.at)));
        s.labels = (key, all.collect());
    }
}
/// What is not connected yet. A line that ends somewhere on a pad is drawn to the middle of the pad.
pub fn ratsnest(b: &Board) -> Vec<(NetName, Pt, Pt)> {
    let mut out = cc_net::ratsnest(b);
    let mut pads: HashMap<&NetName, Vec<(Pt, Vec<Pt>)>> = HashMap::new();
    let open: HashSet<NetName> = out.iter().map(|r| r.0.clone()).collect();
    for f in b.footprints.values() {
        for q in &f.footprint.pads {
            if let Some(n) = f.nets.get(&q.number).filter(|n| open.contains(n)) {
                let pad = (to_board(f, q.at), pad_ring(f, q));
                pads.entry(n).or_default().push(pad);
            }
        }
    }
    for (net, a, z) in &mut out {
        let own = pads.get(net).map_or(&[][..], Vec::as_slice);
        for end in [a, z] {
            if let Some((c, _)) = own.iter().find(|(_, r)| in_pad(*end, r, 1000.0)) {
                *end = *c;
            }
        }
    }
    out
}
