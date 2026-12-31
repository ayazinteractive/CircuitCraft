//! Arcs through three points.
use crate::{Pt, Seg};

/// Largest deviation of a sampled arc from the true arc (nm).
const CHORD_ERR: f64 = 500.0;

/// Circle through three points: centre relative to the first point, start angle and signed sweep.
pub struct Circle {
    pub cx: f64,
    pub cy: f64,
    pub r: f64,
    pub start: f64,
    pub sweep: f64,
}
/// None if the points are on one line.
pub fn arc_of(a: Pt, m: Pt, b: Pt) -> Option<Circle> {
    let rel = |p: Pt| ((p.x.0 - a.x.0) as f64, (p.y.0 - a.y.0) as f64);
    let ((mx, my), (bx, by)) = (rel(m), rel(b));
    let det = 2.0 * (mx * by - my * bx);
    if det == 0.0 {
        return None;
    }
    let (m2, b2) = (mx * mx + my * my, bx * bx + by * by);
    let (cx, cy) = ((by * m2 - my * b2) / det, (mx * b2 - bx * m2) / det);
    let start = (-cy).atan2(-cx);
    let tau = std::f64::consts::TAU;
    let mut sweep = ((by - cy).atan2(bx - cx) - start).rem_euclid(tau);
    if det < 0.0 {
        sweep -= tau;
    }
    Some(Circle {
        cx,
        cy,
        r: cx.hypot(cy),
        start,
        sweep,
    })
}
/// shortcut: arcs are sampled with CHORD_ERR deviation and at most 4096 chords; use analytic distance when finer accuracy is needed.
pub fn flatten(s: &Seg) -> Vec<Pt> {
    let (a, m, b) = match s {
        Seg::Line { a, b } if a == b => return vec![*a],
        Seg::Line { a, b } => return vec![*a, *b],
        Seg::Arc { a, mid, b } => (*a, *mid, *b),
    };
    let Some(Circle {
        cx,
        cy,
        r,
        start,
        sweep,
    }) = arc_of(a, m, b)
    else {
        return vec![a, m, b];
    };
    let step = (8.0 * CHORD_ERR / r.max(1.0))
        .sqrt()
        .min(std::f64::consts::TAU / 128.0);
    let n = (sweep.abs() / step).ceil().clamp(2.0, 4096.0) as usize;
    let mut out = vec![a];
    out.extend((1..n).map(|i| {
        let t = start + sweep * i as f64 / n as f64;
        a + Pt::new(
            (cx + r * t.cos()).round() as i64,
            (cy + r * t.sin()).round() as i64,
        )
    }));
    out.push(b);
    out
}
