//! Polygon booleans and offsets (i_overlay). The i64 engine keeps nm coordinates unscaled and lossless.
use crate::{Nm, Poly, Pt};
use i_overlay::core::{fill_rule::FillRule, overlay::Overlay, overlay_rule::OverlayRule};
use i_overlay::i_float::int::angle::Angle;
use i_overlay::i_float::int::point::IntPoint;
use i_overlay::mesh::int::arc::ArcOptions;
use i_overlay::mesh::int::outline::offset::IntOutlineOffset;
use i_overlay::mesh::int::style::{IntLineJoin, IntOutlineStyle};

type Shape = Vec<Vec<IntPoint<i64>>>;

/// Turns the ring to the wanted direction: the NonZero rule and the offset tell outer rings from holes by direction.
fn ring(r: &[Pt], ccw: bool) -> Vec<IntPoint<i64>> {
    let area: i128 = (1..r.len().saturating_sub(1))
        .map(|i| crate::cross(r[0], r[i], r[i + 1]))
        .sum();
    let mut out: Vec<_> = r.iter().map(|p| IntPoint::new(p.x.0, p.y.0)).collect();
    if (area > 0) != ccw {
        out.reverse();
    }
    out
}
fn shapes(a: &[Poly]) -> Vec<Shape> {
    a.iter()
        .filter(|p| p.outer.len() > 2)
        .map(|p| {
            let holes = p.holes.iter().filter(|h| h.len() > 2);
            std::iter::once(ring(&p.outer, true))
                .chain(holes.map(|h| ring(h, false)))
                .collect()
        })
        .collect()
}
fn polys(s: Vec<Shape>) -> Vec<Poly> {
    s.into_iter()
        .filter_map(|shape| {
            let mut rings = shape
                .into_iter()
                .map(|r| r.into_iter().map(|p| Pt::new(p.x, p.y)).collect());
            Some(Poly {
                outer: rings.next()?,
                holes: rings.collect(),
            })
        })
        .collect()
}
fn boolean(a: &[Poly], b: &[Poly], rule: OverlayRule) -> Vec<Shape> {
    Overlay::<i64>::from_subj_and_clip(&shapes(a), &shapes(b)).overlay(rule, FillRule::NonZero)
}

pub fn union(a: &[Poly]) -> Vec<Poly> {
    polys(boolean(a, &[], OverlayRule::Subject))
}
pub fn difference(a: &[Poly], b: &[Poly]) -> Vec<Poly> {
    polys(boolean(a, b, OverlayRule::Difference))
}
/// Positive grows, negative shrinks; corners are round.
/// The result is empty if a coordinate leaves the safe i64 range.
pub fn offset(a: &[Poly], by: Nm) -> Vec<Poly> {
    let merged = boolean(a, &[], OverlayRule::Subject);
    if by.0 == 0 {
        return polys(merged);
    }
    // 1/64 turn: the chord takes 0.12% of the clearance; the default 45 degrees takes 7.6%.
    let arc = ArcOptions {
        max_step: Angle::from_bits(1 << 26),
        rotation_precision: 32,
    };
    let style = IntOutlineStyle::new(by.0).line_join(IntLineJoin::Round(arc));
    if merged.validate_outline(&style).is_err() {
        return Vec::new();
    }
    polys(merged.outline(&style).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dist_pt_seg, in_ring};
    const MM: i64 = 1_000_000;

    fn sq(x: i64, y: i64, w: i64) -> Poly {
        Poly {
            outer: vec![
                Pt::new(x, y),
                Pt::new(x + w, y),
                Pt::new(x + w, y + w),
                Pt::new(x, y + w),
            ],
            holes: vec![],
        }
    }
    fn area(ps: &[Poly]) -> f64 {
        let ring = |r: &[Pt]| {
            let s: i128 = (1..r.len() - 1)
                .map(|i| crate::cross(r[0], r[i], r[i + 1]))
                .sum();
            s.abs() as f64 / 2.0
        };
        ps.iter()
            .map(|p| ring(&p.outer) - p.holes.iter().map(|h| ring(h)).sum::<f64>())
            .sum()
    }
    #[test]
    fn union_merges_any_winding_without_loss() {
        let mut b = sq(5 * MM + 1, 3, 10 * MM);
        b.outer.reverse();
        let u = union(&[sq(0, 0, 10 * MM), b.clone()]);
        assert_eq!(u.len(), 1);
        assert!(u[0].outer.contains(&Pt::new(15 * MM + 1, 10 * MM + 3)));
        assert_eq!(union(&[sq(0, 0, MM), sq(2 * MM, 0, MM)]).len(), 2);
        assert!(union(&[]).is_empty());
    }
    #[test]
    fn difference_makes_hole() {
        let d = difference(&[sq(0, 0, 10 * MM)], &[sq(4 * MM, 4 * MM, 2 * MM)]);
        assert_eq!((d.len(), d[0].holes.len()), (1, 1));
        assert_eq!(area(&d), 96e12);
        assert_eq!(area(&union(&d)), 96e12);
    }
    #[test]
    fn offset_rounds_grows_and_shrinks() {
        let s = sq(0, 0, 10 * MM);
        let g = offset(std::slice::from_ref(&s), Nm(MM));
        let want = (140.0 + std::f64::consts::PI) * 1e12;
        assert!((area(&g) - want).abs() < want * 1e-3, "{}", area(&g));
        assert!(!in_ring(Pt::new(-MM + 1000, -MM + 1000), &g[0].outer));
        // The corner arc is made of chords, but the clearance never drops by more than 0.2%.
        let o = &g[0].outer;
        let near = (0..o.len())
            .map(|i| dist_pt_seg(Pt::new(0, 0), o[i], o[(i + 1) % o.len()]))
            .fold(f64::MAX, f64::min);
        assert!(near > 0.998 * MM as f64, "{near}");
        assert_eq!(area(&offset(std::slice::from_ref(&s), Nm(-MM))), 64e12);
        assert!(offset(&[s], Nm(-6 * MM)).is_empty());
        let d = difference(&[sq(0, 0, 10 * MM)], &[sq(4 * MM, 4 * MM, 2 * MM)]);
        assert!(offset(&d, Nm(2 * MM))[0].holes.is_empty());
    }
}
