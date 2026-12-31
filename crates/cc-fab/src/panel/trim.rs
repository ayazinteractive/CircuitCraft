//! What lies outside the outline of the board: on a panel the next board or a rail is there, so it must not be made.
use super::*;
use crate::{HAIRLINE, bare_hole};
use cc_geom::ops::{difference, union};
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Lies {
    In,
    Out,
    Across,
}
fn lies(paths: &[Vec<Pt>], half: f64, filled: bool, outer: &[Pt]) -> Lies {
    // A line on the edge itself touches it without crossing.
    let near = half.max(1.0);
    let hit = |w: &[Pt]| closed(outer).any(|(a, b)| dist_seg_seg(w[0], w[1], a, b) < near);
    let first = paths.iter().flatten().next();
    if paths.iter().flat_map(|p| p.windows(2)).any(hit) {
        // A pour or a pad may end on the edge.
        let within = |p: &Pt| in_ring(*p, outer) || outer_gap(*p, outer) <= 1.0;
        let all = half <= 1.0 && paths.iter().flatten().all(within);
        return if all { Lies::In } else { Lies::Across };
    }
    if first.is_none_or(|p| in_ring(*p, outer)) {
        return Lies::In;
    }
    // It may also lie all around the board.
    let covers = |r: &Vec<Pt>| outer.first().is_some_and(|p| in_ring(*p, r));
    if filled && paths.iter().filter(|r| covers(r)).count() % 2 == 1 {
        return Lies::Across;
    }
    Lies::Out
}
/// From a point to the edge of the board.
fn outer_gap(p: Pt, outer: &[Pt]) -> f64 {
    let all = closed(outer).map(|(a, b)| dist_seg_seg(a, b, p, p));
    all.fold(f64::MAX, f64::min)
}
/// How far these points reach over the edge; 0 inside.
fn beyond(ring: &[Pt], half: f64, outer: &[Pt]) -> f64 {
    let far = |p: &Pt| {
        let d = outer_gap(*p, outer);
        half + if in_ring(*p, outer) { -d } else { d }
    };
    ring.iter().map(far).fold(0.0, f64::max)
}
/// The area that a round pen covers from a to b.
fn pen(a: Pt, b: Pt, half: f64) -> Poly {
    let dir = ((b.y - a.y).0 as f64).atan2((b.x - a.x).0 as f64);
    let round = |c: Pt, from: f64| {
        (0..=16).map(move |i| {
            let (s, k) = (from + PI * f64::from(i) / 16.0).sin_cos();
            c + Pt::new((half * k).round() as i64, (half * s).round() as i64)
        })
    };
    let ring = round(b, dir - PI / 2.0).chain(round(a, dir + PI / 2.0));
    solid(&ring.collect::<Vec<_>>())
}
/// What of a shape is on the board, as polygons without holes: a hole would also clear what is drawn below it.
fn clipped(fill: Option<&Poly>, lines: &[Vec<Pt>], half: f64, board: &[Poly]) -> Vec<Poly> {
    let strokes = lines.iter().flat_map(|l| l.windows(2));
    let strokes = strokes.filter(|_| half > 0.0);
    let mut all: Vec<Poly> = strokes.map(|w| pen(w[0], w[1], half)).collect();
    all.extend(fill.cloned());
    let all = union(&all);
    let left = difference(&all, &difference(&all, board));
    let whole = |q: Poly| crate::common::bridged(&q).map_or(q, |r| solid(&r));
    left.into_iter().map(whole).collect()
}
/// How a drawing is printed: its fill, its lines and half the width of the pen.
fn printed(d: &Drawing) -> (Option<Poly>, Vec<Vec<Pt>>, f64) {
    let lines = match &d.kind {
        DrawingKind::Seg(s) => vec![flatten(s)],
        k => crate::common::trace(k),
    };
    let wide = d.width.0 > 0;
    let half = if wide { d.width } else { HAIRLINE }.0 as f64 / 2.0;
    match &d.kind {
        DrawingKind::Poly(q) => (Some(q.clone()), lines, if wide { half } else { 0.0 }),
        DrawingKind::Circle { .. } if !wide => (lines.first().map(|r| solid(r)), lines, 0.0),
        _ => (None, lines, half),
    }
}
fn part(f: &Placed) -> &str {
    [&f.designator, &f.footprint.name]
        .into_iter()
        .find(|n| !n.is_empty())
        .map_or("a part", |n| n)
}
/// The board without what lies outside its outline, and what is to be said about that.
pub(super) struct Trimmed {
    pub board: Board,
    pub drawings: Vec<Drawing>,
    pub said: Vec<(Severity, String)>,
    /// Copper that reaches over the edge: what it is, how far, and whether a plated hole is cut there.
    pub over: Vec<(String, f64, bool)>,
}
pub(super) fn trim(art: &Art, outer: &[Pt]) -> Trimmed {
    let board = [solid(outer)];
    let (mut b, mut drawings) = (art.b.clone(), Vec::new());
    let (mut said, mut over) = (Vec::new(), Vec::new());
    let mut wrong = |what: String, how: &str| {
        said.push((Severity::Error, format!("{} {how}", capital(&what))));
    };
    const GONE: &str = "lies outside the outline and is left out of the panel";
    const CUT: &str = "reaches over the outline and is cut off there";
    let of = |n: &Option<NetName>| n.as_ref().map_or(String::new(), |n| format!(" of {}", n.0));

    let mut layers: BTreeSet<LayerId> = BTreeSet::new();
    let put = |out: &mut Vec<Drawing>, layer, all: Vec<Poly>| {
        out.extend(all.into_iter().map(|q| Drawing {
            layer,
            width: Nm(0),
            kind: DrawingKind::Poly(q),
        }));
    };
    for d in &art.drawings {
        let (fill, lines, half) = printed(d);
        let where_ = if d.layer == EDGE {
            Lies::In
        } else {
            lies(&lines, half, fill.is_some(), outer)
        };
        if where_ == Lies::In {
            drawings.push(d.clone());
            continue;
        }
        if where_ == Lies::Across {
            put(
                &mut drawings,
                d.layer,
                clipped(fill.as_ref(), &lines, half, &board),
            );
        }
        if art.copper.contains(&d.layer) {
            let how = if where_ == Lies::Out { GONE } else { CUT };
            wrong("a drawing on copper".into(), how);
        } else {
            layers.insert(d.layer);
        }
    }
    b.tracks.retain(|_, t| {
        let (path, half) = (vec![flatten(&t.seg)], t.width.0 as f64 / 2.0);
        let how = match lies(&path, half, false, outer) {
            Lies::In => return true,
            Lies::Out => GONE,
            Lies::Across => {
                put(&mut drawings, t.layer, clipped(None, &path, half, &board));
                CUT
            }
        };
        wrong(format!("a track{}", of(&t.net)), how);
        false
    });
    b.vias.retain(|_, v| {
        let what = format!("a via{}", of(&v.net));
        let half = v.size.0 as f64 / 2.0;
        match lies(&[vec![v.at, v.at]], half, false, outer) {
            Lies::In => {}
            Lies::Out => {
                wrong(what, GONE);
                return false;
            }
            Lies::Across => {
                let cut = outer_gap(v.at, outer) < v.drill.0 as f64 / 2.0;
                over.push((what, beyond(&[v.at], half, outer), cut));
            }
        }
        true
    });
    for z in b.zones.values_mut().filter(|z| !z.keepout) {
        let what = format!("the pour{}", of(&z.net));
        for fill in z.fill.values_mut() {
            let mut left = Vec::with_capacity(fill.len());
            for q in std::mem::take(fill) {
                let close = |r: &Vec<Pt>| r.iter().chain(r.first()).copied().collect();
                let rings: Vec<Vec<Pt>> = std::iter::once(&q.outer)
                    .chain(&q.holes)
                    .map(close)
                    .collect();
                match lies(&rings, 0.0, true, outer) {
                    Lies::In => left.push(q),
                    Lies::Out => wrong(what.clone(), GONE),
                    Lies::Across => {
                        let all = [q];
                        left.extend(difference(&all, &difference(&all, &board)));
                        wrong(what.clone(), CUT);
                    }
                }
            }
            *fill = left;
        }
    }
    b.footprints.retain(|_, f| {
        let body = corners(body(f)).map(|q| place(q, f.at, f.rot, f.back));
        let name = part(f).to_owned();
        let place = |pad: &Pad| -> (Vec<Pt>, Lies) {
            let on = |pad: &Pad| {
                outline(pad)
                    .into_iter()
                    .map(|q| on_board(f, pad, q))
                    .collect()
            };
            let hole = pad.drill.as_ref().map(|d| crate::common::drilled(pad, d));
            let mut ring: Vec<Pt> = on(pad);
            // The hole counts where it is larger than the pad, as that of a peg can be.
            if let Some(h) = hole.filter(|h| h.size.x > pad.size.x || h.size.y > pad.size.y) {
                ring = on(&h);
            }
            ring.extend(ring.first().copied());
            let at = lies(std::slice::from_ref(&ring), 0.0, true, outer);
            (ring, at)
        };
        let all: Vec<(Vec<Pt>, Lies)> = f.footprint.pads.iter().map(place).collect();
        let off = all.iter().all(|p| p.1 == Lies::Out) && !meet(&body, outer);
        if off {
            wrong(name, GONE);
            return false;
        }
        for (pad, (ring, at)) in f.footprint.pads.iter().zip(&all) {
            let hole = bare_hole(pad);
            let kind = if hole { "a hole" } else { "a pad" };
            match at {
                Lies::In => {}
                Lies::Out => wrong(format!("{kind} of {name}"), GONE),
                Lies::Across => {
                    let far = beyond(ring, 0.0, outer);
                    let cut = pad.drill.as_ref().is_some_and(|d| {
                        let own = crate::common::drilled(pad, d);
                        let ring: Vec<Pt> = outline(&own)
                            .into_iter()
                            .map(|q| on_board(f, &own, q))
                            .collect();
                        d.plated && meet(&ring, outer) && !ring.iter().all(|p| in_ring(*p, outer))
                    });
                    over.push((format!("{kind} of {name}"), far, cut));
                }
            }
        }
        let mut at = all.iter().map(|p| p.1);
        f.footprint.pads.retain(|_| at.next() != Some(Lies::Out));
        true
    });
    if !layers.is_empty() {
        let name = |l: &LayerId| {
            let own = art.b.layers.iter().find(|x| x.id == *l);
            own.map_or(format!("layer {}", l.0), |l| l.name.clone())
        };
        let names: Vec<String> = layers.iter().map(name).collect();
        said.push((
            Severity::Info,
            format!(
                "Drawings outside the outline are left out of the panel, on {}",
                names.join(", ")
            ),
        ));
    }
    Trimmed {
        board: b,
        drawings,
        said,
        over,
    }
}
