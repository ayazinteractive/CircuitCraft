//! Parts that need the same place on the board.
use crate::finding;
use cc_geom::{Poly, Pt, place};
use cc_model::*;

/// F.CrtYd of a part as it is in the library, on the front.
const COURTYARD: LayerId = LayerId(47);
/// Rounding of turned parts; a square of 10 µm.
const LEAST: i128 = 100_000_000;

/// The closed rings of the courtyard on the board.
fn rings(f: &Placed) -> Vec<Vec<Pt>> {
    let mut open: Vec<Vec<Pt>> = Vec::new();
    let mut out: Vec<Vec<Pt>> = Vec::new();
    for d in f.footprint.drawings.iter().filter(|d| d.layer == COURTYARD) {
        match &d.kind {
            DrawingKind::Poly(p) => out.push(p.outer.clone()),
            DrawingKind::Seg(s) => open.push(flatten(s)),
            DrawingKind::Circle { c, r } => {
                let at = |x: i64, y: i64| *c + Pt::new(x * r.0, y * r.0);
                let half = |a, mid, b| flatten(&Seg::Arc { a, mid, b });
                let mut ring = half(at(1, 0), at(0, 1), at(-1, 0));
                ring.extend(half(at(-1, 0), at(0, -1), at(1, 0)));
                out.push(ring);
            }
            DrawingKind::Text { .. } => {}
        }
    }
    while let Some(mut ring) = open.pop() {
        while ring.first() != ring.last() {
            let end = ring.last().copied();
            let Some(i) = open
                .iter()
                .position(|s| s.first().copied() == end || s.last().copied() == end)
            else {
                break;
            };
            let mut s = open.swap_remove(i);
            if s.first().copied() != end {
                s.reverse();
            }
            ring.extend(s.into_iter().skip(1));
        }
        if ring.len() > 3 && ring.first() == ring.last() {
            ring.pop();
            out.push(ring);
        }
    }
    for q in out.iter_mut().flatten() {
        *q = place(*q, f.at, f.rot, f.back);
    }
    out
}
fn area(all: &[Poly]) -> i128 {
    let ring = |r: &Vec<Pt>| {
        let next = r.iter().cycle().skip(1);
        let twice: i128 = r
            .iter()
            .zip(next)
            .map(|(a, b)| cc_geom::cross(Pt::default(), *a, *b))
            .sum();
        twice.abs() / 2
    };
    all.iter()
        .map(|p| ring(&p.outer) - p.holes.iter().map(ring).sum::<i128>())
        .sum()
}
fn span(r: &[Vec<Pt>]) -> Option<(Pt, Pt)> {
    let all = || r.iter().flatten();
    Some((
        Pt {
            x: all().map(|q| q.x).min()?,
            y: all().map(|q| q.y).min()?,
        },
        Pt {
            x: all().map(|q| q.x).max()?,
            y: all().map(|q| q.y).max()?,
        },
    ))
}
pub(crate) fn check(b: &Board, cancel: &Cancel, out: &mut Vec<Finding>) {
    let mut all: Vec<_> = b
        .footprints
        .iter()
        .filter_map(|(id, f)| {
            let r = rings(f);
            Some((span(&r)?, r, *id, f))
        })
        .collect();
    all.sort_by_key(|x| x.0.0.x);
    for (i, (a, ring, id, f)) in all.iter().enumerate() {
        if cancel.is_cancelled() {
            return;
        }
        let near = all.iter().skip(i + 1).take_while(|x| x.0.0.x < a.1.x);
        for (c, other, id2, g) in near {
            if f.back != g.back || c.0.y >= a.1.y || c.1.y <= a.0.y {
                continue;
            }
            let poly = |r: &Vec<Vec<Pt>>| -> Vec<Poly> {
                r.iter()
                    .map(|q| Poly {
                        outer: q.clone(),
                        holes: vec![],
                    })
                    .collect()
            };
            let (p, q) = (poly(ring), poly(other));
            if area(&p) - area(&cc_geom::ops::difference(&p, &q)) <= LEAST {
                continue;
            }
            let at = Pt {
                x: Nm((a.0.x.max(c.0.x).0 + a.1.x.min(c.1.x).0) / 2),
                y: Nm((a.0.y.max(c.0.y).0 + a.1.y.min(c.1.y).0) / 2),
            };
            let m = format!(
                "{} and {} need the same place: their courtyards overlap",
                f.designator, g.designator
            );
            let mut x = finding(
                "courtyard-overlap",
                m,
                at,
                vec![Item::Footprint(*id), Item::Footprint(*id2)],
            );
            x.severity = Severity::Warning;
            out.push(x);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlap_is_found_and_touching_is_not() {
        let line = |a: Pt, b: Pt| Drawing {
            layer: COURTYARD,
            width: Nm(50_000),
            kind: DrawingKind::Seg(Seg::Line { a, b }),
        };
        let c = [
            Pt::mm(-1.0, -1.0),
            Pt::mm(1.0, -1.0),
            Pt::mm(1.0, 1.0),
            Pt::mm(-1.0, 1.0),
        ];
        // Two of the sides run the other way round.
        let drawings = vec![
            line(c[0], c[1]),
            line(c[2], c[1]),
            line(c[2], c[3]),
            line(c[0], c[3]),
        ];
        let run = |x: f64, rot: i32, back: bool| {
            let mut b = Board::default();
            for (at, rot, back) in [(Pt::default(), 0, false), (Pt::mm(x, 0.0), rot, back)] {
                let f = Placed {
                    symbol: None,
                    designator: format!("R{}", b.footprints.len() + 1),
                    footprint: Footprint {
                        drawings: drawings.clone(),
                        ..Default::default()
                    },
                    at,
                    rot: Angle(rot),
                    back,
                    locked: false,
                    nets: Default::default(),
                    not_fitted: false,
                    value: String::new(),
                };
                b.footprints
                    .insert(FootprintId(b.footprints.len() as u128 + 1), f);
            }
            let mut out = Vec::new();
            check(&b, &Cancel::default(), &mut out);
            out.into_iter().map(|f| f.message).collect::<Vec<_>>()
        };
        assert!(run(1.9, 0, false)[0].starts_with("R1 and R2"));
        assert!(run(2.0, 0, false).is_empty());
        // The corner of a square turned by 45 degrees reaches out to 1.414.
        assert_eq!(
            (
                run(2.4, 45_000, false).len(),
                run(2.42, 45_000, false).len()
            ),
            (1, 0)
        );
        assert!(run(0.0, 0, true).is_empty());
    }
}
