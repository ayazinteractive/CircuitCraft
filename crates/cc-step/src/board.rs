//! A board with its parts as one STEP assembly.
use crate::region::{Curve, Hole, P, bounds, cut};
use crate::vec::{Frame, V};
use crate::write::Pen;
use cc_geom::{dist, place};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// When the stackup has no thickness.
const THICKNESS: f64 = 1.6;
/// Ends of the board edge this close are joined, nm.
const JOIN: f64 = 10_000.0;
const PIECES: usize = 20_000;
/// Green solder mask over laminate, as on the canvas.
const MASK: [u8; 3] = [24, 84, 54];

pub struct Options<'a> {
    pub name: &'a str,
    pub parts: bool,
    pub vias: bool,
    pub fitted: &'a dyn Fn(&Placed) -> bool,
    /// Finds the file of a model path.
    pub locate: fn(&str) -> Option<PathBuf>,
    pub cancel: &'a Cancel,
}
/// A part, or one of its models, that is not in the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Missing {
    pub designator: String,
    /// Empty if the footprint names none.
    pub model: String,
    pub reason: String,
}
pub struct Export {
    pub bytes: Vec<u8>,
    /// Parts with at least one body, and the different models they use.
    pub parts: usize,
    pub models: usize,
    pub missing: Vec<Missing>,
    pub notes: Vec<String>,
    /// The lower left corner of the board edge, which is 0, 0 in the file; z = 0 is the underside.
    pub origin: Pt,
    pub size: [f64; 3],
}

/// From a model's file to a board with y up: three factors and the shift per row, millimetres. z = 0 is the underside
/// of the board and `thickness` its top.
pub fn placement(m: &Model3d, at: Pt, rot: Angle, back: bool, thickness: f64) -> [[f64; 4]; 3] {
    let side = if back { -1.0 } else { 1.0 };
    let turn = |v: V| {
        // y points down on the board, and the back is mirrored before the part is turned.
        let (s, c) = exact(f64::from(rot.0) / 1000.0);
        let (x, y) = (side * v[0], -v[1]);
        [x * c + y * s, x * s - y * c, side * v[2]]
    };
    let columns = [0, 1, 2].map(|k| {
        // Scaled first, then turned clockwise around x, y and z.
        let mut v = [0.0; 3];
        v[k] = m.scale[k];
        for (axis, angle) in m.rotate.iter().enumerate() {
            let (s, c) = exact(-angle);
            let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
            (v[a], v[b]) = (v[a] * c - v[b] * s, v[a] * s + v[b] * c);
        }
        turn(v)
    });
    let shift = turn(m.offset);
    let top = if back { 0.0 } else { thickness };
    let o = [at.x.to_mm(), -at.y.to_mm(), top];
    let [x, y, z] = columns;
    [0, 1, 2].map(|r| [x[r], y[r], z[r], shift[r] + o[r]])
}
/// Sine and cosine; quarter turns have no rounding.
fn exact(degrees: f64) -> (f64, f64) {
    let (s, c) = degrees.to_radians().sin_cos();
    if degrees % 90.0 == 0.0 {
        (s.round(), c.round())
    } else {
        (s, c)
    }
}
fn rigid(m: &Model3d) -> Result<(), String> {
    let sane = |v: &f64| v.abs() < 1e6;
    if !m.offset.iter().chain(&m.rotate).all(sane) {
        return Err("its position is not usable".into());
    }
    let one = |v: &f64| (v - 1.0).abs() < 1e-9;
    let [x, y, z] = m.scale;
    m.scale.iter().all(one).then_some(()).ok_or_else(|| {
        format!("it is scaled by {x}, {y}, {z}, which a STEP assembly cannot express")
    })
}

pub fn export(b: &Board, o: &Options) -> Result<Export, String> {
    let rings = edge(b)?;
    // Seen from one of its corners first: rounding must not grow with the distance from the sheet's corner.
    let first = rings
        .iter()
        .flatten()
        .map(ends)
        .next()
        .unwrap_or_default()
        .0;
    let from = |c: Pt| {
        move |p: Pt| {
            [
                (p.x.0 as f64 - c.x.0 as f64) / 1e6,
                (c.y.0 as f64 - p.y.0 as f64) / 1e6,
            ]
        }
    };
    let see = |c: Pt| -> Vec<Vec<Curve>> {
        let ring = |r: &Vec<Seg>| r.iter().map(|s| curve(s, from(c))).collect();
        rings.iter().map(ring).collect()
    };
    let [lo, hi] = bounds(&see(first).concat());
    let origin = first + Pt::mm(lo[0], -lo[1]);
    let far = first + Pt::mm(hi[0], -hi[1]);
    let mut notes = Vec::new();
    let holes = holes(b, o.vias, from(origin), &mut notes);
    let faces = cut(see(origin), &holes)?;
    let sum: f64 = b.layers.iter().map(|l| l.thickness.to_mm().max(0.0)).sum();
    let thickness = if sum > 0.0 { sum } else { THICKNESS };
    if sum <= 0.0 {
        notes.push(format!(
            "The stackup has no thickness, {THICKNESS} mm is used"
        ));
    }
    stop(o)?;
    let mut pen = Pen::new(o.name);
    let board = pen.plate(&format!("{} PCB", o.name), &faces, thickness, MASK);
    pen.place(&board, "PCB", &Frame::WORLD);

    let mut missing = Vec::new();
    let mut known = BTreeMap::new();
    let mut parts = 0;
    for f in b.footprints.values().filter(|f| o.parts && (o.fitted)(f)) {
        let name = if f.designator.trim().is_empty() {
            &f.footprint.name
        } else {
            &f.designator
        };
        let mut absent = |model: &str, reason: String| {
            missing.push(Missing {
                designator: name.clone(),
                model: model.into(),
                reason,
            });
        };
        if f.footprint.models.is_empty() {
            absent("", "the footprint has no 3D model".into());
        }
        let mut there = false;
        for m in &f.footprint.models {
            stop(o)?;
            if let Err(why) = rigid(m) {
                absent(&m.path, why);
                continue;
            }
            let Some(path) = (o.locate)(&m.path) else {
                absent(&m.path, "the model is not installed as a STEP file".into());
                continue;
            };
            match known.entry(path).or_insert_with_key(|p| pen.model(p)) {
                Err(why) => absent(&m.path, why.clone()),
                Ok(shapes) => {
                    let t = placement(m, f.at - origin, f.rot, f.back, thickness);
                    let column = |k: usize| [0, 1, 2].map(|r| t[r][k]);
                    let to = Frame {
                        o: column(3),
                        x: column(0),
                        y: column(1),
                        z: column(2),
                    };
                    shapes.iter().for_each(|s| pen.place(s, name, &to));
                    there = true;
                }
            }
        }
        parts += usize::from(there);
    }
    Ok(Export {
        bytes: pen.finish(),
        parts,
        models: known.values().filter(|m| m.is_ok()).count(),
        missing,
        notes,
        origin,
        size: [
            (far.x - origin.x).to_mm(),
            (origin.y - far.y).to_mm(),
            thickness,
        ],
    })
}
fn stop(o: &Options) -> Result<(), String> {
    if o.cancel.is_cancelled() {
        return Err("Cancelled".into());
    }
    Ok(())
}
fn curve(s: &Seg, at: impl Fn(Pt) -> P) -> Curve {
    let (a, b) = ends(s);
    if let Seg::Arc { a, mid, b } = *s
        && let Some(k) = arc_of(a, mid, b)
    {
        let o = at(a);
        let c = [o[0] + k.cx / 1e6, o[1] - k.cy / 1e6];
        // y is the other way up.
        return Curve {
            a: o,
            b: at(b),
            ..Curve::arc(c, k.r / 1e6, -k.start, -k.sweep)
        };
    }
    Curve::line(at(a), at(b))
}
fn ends(s: &Seg) -> (Pt, Pt) {
    let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = s;
    (*a, *b)
}

/// The holes and slots of the pads, and of vias if wanted. Each one once.
fn holes(b: &Board, vias: bool, at: impl Fn(Pt) -> P, notes: &mut Vec<String>) -> Vec<Hole> {
    let mut all: BTreeSet<(Pt, Pt, i64)> = BTreeSet::new();
    for f in b.footprints.values() {
        for pad in &f.footprint.pads {
            let Some(d) = &pad.drill else { continue };
            let (w, h) = (d.size.x.0, d.size.y.0);
            if w <= 0 || h <= 0 {
                continue;
            }
            let half = Pt::new((w - h).max(0) / 2, (h - w).max(0) / 2);
            let to = |p| place(place(p, pad.at, pad.rot, false), f.at, f.rot, f.back);
            let (p, q) = (to(Pt::default() - half), to(half));
            all.insert((p.min(q), p.max(q), w.min(h)));
        }
    }
    let mut partial = 0;
    for v in b.vias.values().filter(|v| vias && v.drill.0 > 0) {
        if [(F_CU, B_CU), (B_CU, F_CU)].contains(&(v.from, v.to)) {
            all.insert((v.at, v.at, v.drill.0));
        } else {
            partial += 1;
        }
    }
    if partial > 0 {
        notes.push(format!(
            "{partial} blind and buried vias are not cut, their holes do not go through the board"
        ));
    }
    let hole = |(p, q, d): (Pt, Pt, i64)| Hole {
        p: at(p),
        q: at(q),
        r: d as f64 / 2e6,
    };
    all.into_iter().map(hole).collect()
}

/// A drawing of a footprint on the board.
fn moved(k: &DrawingKind, f: &Placed) -> DrawingKind {
    let to = |p: &Pt| place(*p, f.at, f.rot, f.back);
    let ring = |r: &Vec<Pt>| r.iter().map(to).collect();
    match k {
        DrawingKind::Seg(Seg::Line { a, b }) => DrawingKind::Seg(Seg::Line { a: to(a), b: to(b) }),
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => DrawingKind::Seg(Seg::Arc {
            a: to(a),
            mid: to(mid),
            b: to(b),
        }),
        DrawingKind::Circle { c, r } => DrawingKind::Circle { c: to(c), r: *r },
        DrawingKind::Poly(p) => DrawingKind::Poly(Poly {
            outer: ring(&p.outer),
            holes: p.holes.iter().map(ring).collect(),
        }),
        t @ DrawingKind::Text { .. } => t.clone(),
    }
}
/// The closed rings of the board edge, in no particular order.
fn edge(b: &Board) -> Result<Vec<Vec<Seg>>, String> {
    let on_edge = |d: &&Drawing| d.layer == EDGE;
    let mut kinds: Vec<DrawingKind> = b.outline.iter().map(|d| d.kind.clone()).collect();
    kinds.extend(b.drawings.values().filter(on_edge).map(|d| d.kind.clone()));
    for f in b.footprints.values() {
        let own = f.footprint.drawings.iter().filter(on_edge);
        kinds.extend(own.map(|d| moved(&d.kind, f)));
    }
    let (mut out, mut open, mut seen) = (Vec::new(), Vec::new(), BTreeSet::new());
    for k in kinds {
        match k {
            DrawingKind::Seg(s) => {
                let (a, b) = ends(&s);
                let mid = match s {
                    Seg::Line { .. } => a.min(b),
                    Seg::Arc { mid, .. } => mid,
                };
                // Some boards have the same line twice.
                if a != b && seen.insert((a.min(b), mid, a.max(b))) {
                    open.push(s);
                }
            }
            DrawingKind::Circle { c, r } if r.0 > 0 => {
                let [side, up] = [Pt::new(r.0, 0), Pt::new(0, r.0)];
                let arc = |a, mid, b| Seg::Arc { a, mid, b };
                if seen.insert((c, c, c + side)) {
                    out.push(vec![
                        arc(c + side, c + up, c - side),
                        arc(c - side, c - up, c + side),
                    ]);
                }
            }
            DrawingKind::Poly(p) => {
                for mut r in std::iter::once(p.outer).chain(p.holes) {
                    r.dedup();
                    if r.len() > 1 && r.first() == r.last() {
                        r.pop();
                    }
                    let next = r.iter().cycle().skip(1);
                    let line = |(a, b): (&Pt, &Pt)| Seg::Line { a: *a, b: *b };
                    if r.len() > 2 {
                        out.push(r.iter().zip(next).map(line).collect());
                    }
                }
            }
            _ => {}
        }
    }
    if open.len() + out.iter().map(Vec::len).sum::<usize>() > PIECES {
        return Err("the board edge has too many pieces".into());
    }
    // shortcut: compares every piece with every other, needs an index for edges of many thousand pieces
    while let Some(first) = open.pop() {
        let (start, mut at) = ends(&first);
        let mut ring = vec![first];
        while dist(start, at) > JOIN {
            let far = |s: &Seg| dist(ends(s).0, at).min(dist(ends(s).1, at));
            let next = open.iter().map(far).enumerate();
            let next = next.min_by(|a, b| a.1.total_cmp(&b.1));
            let Some((i, _)) = next.filter(|n| n.1 <= JOIN) else {
                return Err(format!(
                    "the board edge is not closed near {} mm, {} mm",
                    at.x.to_mm(),
                    at.y.to_mm()
                ));
            };
            let s = open.swap_remove(i);
            let (a, b) = ends(&s);
            let end = if dist(b, at) < dist(a, at) { a } else { b };
            ring.push(match s {
                Seg::Line { .. } => Seg::Line { a: at, b: end },
                Seg::Arc { mid, .. } => Seg::Arc { a: at, mid, b: end },
            });
            at = end;
        }
        if let Some(Seg::Line { b, .. } | Seg::Arc { b, .. }) = ring.last_mut() {
            *b = start;
        }
        out.push(ring);
    }
    if out.is_empty() {
        return Err("the board has no edge".into());
    }
    Ok(out)
}
