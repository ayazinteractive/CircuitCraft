//! What the fabrication files and the KiCad file must agree on: pad openings and designator positions.
use cc_geom::{cross, dist_seg_seg, in_ring, place};
use cc_model::*;
use std::borrow::Cow;

/// Text height of a designator; the pen is 15 % of it.
pub const HEIGHT: Nm = Nm(1_000_000);
/// Free space around a designator.
const GAP: Nm = Nm(150_000);
const F_FAB: LayerId = LayerId(49);
const B_FAB: LayerId = LayerId(48);

pub fn centre(a: Pt, m: Pt, b: Pt) -> Option<Pt> {
    let f = |p: Pt| ((p.x.0 - a.x.0) as f64, (p.y.0 - a.y.0) as f64);
    let ((mx, my), (bx, by)) = (f(m), f(b));
    let d = 2.0 * (mx * by - my * bx);
    if d == 0.0 {
        return None;
    }
    let (m2, b2) = (mx * mx + my * my, bx * bx + by * by);
    let (x, y) = ((by * m2 - my * b2) / d, (mx * b2 - bx * m2) / d);
    Some(a + Pt::new(x.round() as i64, y.round() as i64))
}
/// Local (unrotated) outline of the pad.
pub fn outline(pad: &Pad) -> Vec<Pt> {
    let (w, h) = (pad.size.x.0 / 2, pad.size.y.0 / 2);
    let r = match &pad.shape {
        PadShape::Polygon(p) => return p.clone(),
        PadShape::Rect => 0,
        PadShape::RoundRect { radius } => radius.0.clamp(0, w.min(h).max(0)),
        PadShape::Round | PadShape::Oval => w.min(h),
    };
    if r == 0 {
        return vec![
            Pt::new(-w, -h),
            Pt::new(w, -h),
            Pt::new(w, h),
            Pt::new(-w, h),
        ];
    }
    let corners = [
        (w - r, h - r),
        (r - w, h - r),
        (r - w, r - h),
        (w - r, r - h),
    ];
    let mut out = Vec::new();
    for (q, (cx, cy)) in corners.into_iter().enumerate() {
        for i in 0..=8 {
            let (s, c) = ((q * 8 + i) as f64 * std::f64::consts::PI / 16.0).sin_cos();
            out.push(Pt::new(
                cx + (r as f64 * c).round() as i64,
                cy + (r as f64 * s).round() as i64,
            ));
        }
    }
    out.dedup();
    out
}
/// The one rule for a hole without copper: an unplated pad whose drill covers it, such as a mounting hole or a peg.
pub fn bare_hole(pad: &Pad) -> bool {
    let Some(d) = pad.drill.as_ref().filter(|d| !d.plated) else {
        return false;
    };
    if matches!(pad.shape, PadShape::Round | PadShape::Oval) {
        return pad.size.x <= d.size.x && pad.size.y <= d.size.y;
    }
    let (w, h) = (d.size.x.0 / 2, d.size.y.0 / 2);
    let r = w.min(h);
    let (a, b) = (Pt::new(r - w, r - h), Pt::new(w - r, h - r));
    // The corners are rounded to whole nanometres.
    let inside = |p: &Pt| dist_seg_seg(a, b, *p, *p) <= r as f64 + 2.0;
    outline(pad).iter().all(inside)
}
/// The hole of a pad as a shape of its own.
pub fn drilled(pad: &Pad, d: &Drill) -> Pad {
    Pad {
        size: d.size,
        shape: PadShape::Round,
        ..pad.clone()
    }
}

/// The pad as large as its opening on a mask or paste layer: nothing when its margin closes it, several pieces when a
/// shrunk polygon falls apart. On other layers it is the pad itself. The board has no margin of its own, so 0 is an
/// opening of the size of the copper.
pub fn opening(pad: &Pad, layer: LayerId) -> Vec<Cow<'_, Pad>> {
    let m = pad.margin;
    let (by, ratio) = match layer {
        F_MASK | B_MASK => (m.mask.0, 0.0),
        F_PASTE | B_PASTE => (m.paste.0, m.paste_ratio),
        _ => (0, 0.0),
    };
    if by == 0 && ratio == 0.0 {
        return vec![Cow::Borrowed(pad)];
    }
    let grow = |v: Nm| by + (v.0 as f64 * ratio).round() as i64;
    if let PadShape::Polygon(ring) = &pad.shape {
        let (lo, hi) = bounds(ring.iter()).unwrap_or_default();
        let (x, y) = ((lo.x.0 + hi.x.0) / 2, (lo.y.0 + hi.y.0) / 2);
        let scale = |v: Nm, mid: i64| v.0 + ((v.0 - mid) as f64 * 2.0 * ratio).round() as i64;
        let scaled = |p: &Pt| Pt::new(scale(p.x, x), scale(p.y, y));
        if ratio <= -0.5 {
            return Vec::new();
        }
        let solid = Poly {
            outer: ring.iter().map(scaled).collect(),
            holes: Vec::new(),
        };
        let pieces = cc_geom::ops::offset(&[solid], Nm(by));
        let piece = |q: Poly| {
            // A hole that cannot be joined lies outside its ring, which no offset makes.
            let ring = bridged(&q).unwrap_or(q.outer);
            Cow::Owned(Pad {
                shape: PadShape::Polygon(ring),
                ..pad.clone()
            })
        };
        return pieces.into_iter().map(piece).collect();
    }
    let mut out = pad.clone();
    if let PadShape::RoundRect { radius } = &mut out.shape {
        radius.0 = (radius.0 + grow(pad.size.x.min(pad.size.y))).max(0);
    }
    out.size = Pt {
        x: Nm(pad.size.x.0 + 2 * grow(pad.size.x)),
        y: Nm(pad.size.y.0 + 2 * grow(pad.size.y)),
    };
    let open = out.size.x.0 > 0 && out.size.y.0 > 0;
    open.then_some(Cow::Owned(out)).into_iter().collect()
}
/// One ring for a shape with holes: each hole is joined to the outer ring by a zero-width bridge that runs right from its rightmost corner.
pub fn bridged(p: &Poly) -> Result<Vec<Pt>, String> {
    // A hole runs the other way round than the outer ring; otherwise the two add up to a filled shape.
    let clockwise = |r: &[Pt]| {
        let o = r.first().copied().unwrap_or_default();
        r.windows(2).map(|w| cross(o, w[0], w[1])).sum::<i128>() > 0
    };
    let mut rings = p.holes.clone();
    for r in &mut rings {
        if clockwise(r) == clockwise(&p.outer) {
            r.reverse();
        }
    }
    let mut out = p.outer.clone();
    let mut holes: Vec<_> = rings
        .iter()
        .filter_map(|h| Some((h.iter().enumerate().max_by_key(|(_, q)| q.x)?, h)))
        .collect();
    // Rightmost first: any hole that could block the bridge is already part of the ring.
    holes.sort_by_key(|((_, q), _)| std::cmp::Reverse(q.x));
    for ((start, m), hole) in holes {
        let (i, x) = (0..out.len())
            .filter_map(|i| {
                let (a, b) = (out[i], out[(i + 1) % out.len()]);
                if (a.y > m.y) == (b.y > m.y) {
                    return None;
                }
                let run = i128::from(b.x.0 - a.x.0) * i128::from(m.y.0 - a.y.0);
                let x = a.x.0 + (run / i128::from(b.y.0 - a.y.0)) as i64;
                (x >= m.x.0).then_some((i, x))
            })
            .min_by_key(|(_, x)| *x)
            .ok_or("a shape has a hole outside its outer ring")?;
        let foot = Pt { x: Nm(x), y: m.y };
        let (tail, head) = hole.split_at(start);
        let bridge: Vec<Pt> = [foot]
            .iter()
            .chain(head)
            .chain(tail)
            .chain([m, &foot])
            .copied()
            .collect();
        out.splice(i + 1..i + 1, bridge);
    }
    Ok(out)
}

/// A traced shape with the space it needs around it.
struct Shape {
    path: Vec<Pt>,
    gap: Nm,
    /// Corners of the box around it, with the gap.
    lo: Pt,
    hi: Pt,
}
impl Shape {
    fn new(path: Vec<Pt>, width: Nm) -> Self {
        let gap = GAP + Nm(width.0.max(0) / 2);
        let g = Pt { x: gap, y: gap };
        let (lo, hi) = bounds(path.iter()).unwrap_or_default();
        Shape {
            path,
            gap,
            lo: lo - g,
            hi: hi + g,
        }
    }
    fn beside(&self, [lo, _, hi, _]: &[Pt; 4]) -> bool {
        hi.x < self.lo.x || hi.y < self.lo.y || self.hi.x < lo.x || self.hi.y < lo.y
    }
    /// Is the line of the shape too close to the text?
    fn near(&self, text: &[Pt; 4]) -> bool {
        let close = |(p, q): (Pt, Pt)| {
            (0..4).any(|i| dist_seg_seg(p, q, text[i], text[(i + 1) % 4]) < self.gap.0 as f64)
        };
        !self.beside(text)
            && (self.path.first().is_some_and(|p| in_ring(*p, text))
                || self.path.windows(2).any(|w| close((w[0], w[1]))))
    }
    /// The same, or is the text inside the shape?
    fn hits(&self, text: &[Pt; 4]) -> bool {
        !self.beside(text) && (in_ring(text[0], &self.path) || self.near(text))
    }
}
/// Shapes that can be asked for by place, so that a board with thousands of parts stays quick.
#[derive(Default)]
struct Busy {
    all: Vec<Shape>,
    cells: std::collections::HashMap<(i64, i64), Vec<usize>>,
    /// Those that would fill too many cells.
    wide: Vec<usize>,
}
impl Busy {
    const CELL: i64 = 4_000_000;
    fn cells(lo: Pt, hi: Pt) -> impl Iterator<Item = (i64, i64)> {
        let n = |v: Nm| v.0.div_euclid(Self::CELL);
        let (x, y) = (n(lo.x)..=n(hi.x), n(lo.y)..=n(hi.y));
        x.flat_map(move |x| y.clone().map(move |y| (x, y)))
    }
    fn push(&mut self, s: Shape) {
        let i = self.all.len();
        if Self::cells(s.lo, s.hi).nth(64).is_some() {
            self.wide.push(i);
        } else {
            for c in Self::cells(s.lo, s.hi) {
                self.cells.entry(c).or_default().push(i);
            }
        }
        self.all.push(s);
    }
    fn hits(&self, text: &[Pt; 4]) -> usize {
        let near = Self::cells(text[0], text[2]).filter_map(|c| self.cells.get(&c));
        let mut near: Vec<usize> = near.flatten().chain(&self.wide).copied().collect();
        near.sort_unstable();
        near.dedup();
        near.iter().filter(|i| self.all[**i].hits(text)).count()
    }
}
fn boxed(c: Pt, half: Pt) -> [Pt; 4] {
    let other = Pt {
        x: half.x,
        y: Nm(0) - half.y,
    };
    [c - half, c + other, c + half, c - other]
}
/// Half the size of a text; marks and descenders reach beyond the cap height.
fn half(text: &str, height: Nm) -> Pt {
    let plain = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit();
    let tall = if text.chars().all(plain) { 60 } else { 100 };
    let n = i64::try_from(text.chars().count()).unwrap_or(i64::MAX);
    Pt::new(
        height.0.saturating_mul(n) / 2,
        height.0.saturating_mul(tall) / 100,
    )
}
/// Closed for circles, polygons and texts, open for segments.
pub(crate) fn trace(kind: &DrawingKind) -> Vec<Vec<Pt>> {
    let turn = |c: Pt, p: Pt, n: i32, step: i32| -> Vec<Pt> {
        let at = |i| place(p - c, c, Angle(i * step), false);
        (0..=n).map(at).collect()
    };
    let close = |r: &Vec<Pt>| r.iter().chain(r.first()).copied().collect();
    match kind {
        DrawingKind::Seg(Seg::Line { a, b }) => vec![vec![*a, *b]],
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => match centre(*a, *mid, *b) {
            None => vec![vec![*a, *b]],
            Some(c) => {
                let angle = |p: Pt| ((c.y.0 - p.y.0) as f64).atan2((p.x.0 - c.x.0) as f64);
                let full = std::f64::consts::TAU;
                let mut sweep = (angle(*b) - angle(*a)).rem_euclid(full);
                if cross(*a, *mid, *b) > 0 {
                    sweep -= full;
                }
                let step = (sweep.to_degrees() * 1000.0 / 32.0) as i32;
                let mut path = turn(c, *a, 31, step);
                path.push(*b);
                vec![path]
            }
        },
        DrawingKind::Circle { c, r } => {
            vec![turn(*c, *c + Pt { x: *r, y: Nm(0) }, 32, 11_250)]
        }
        DrawingKind::Poly(p) => std::iter::once(&p.outer)
            .chain(&p.holes)
            .map(close)
            .collect(),
        DrawingKind::Text {
            at,
            text,
            height,
            rot,
        } => {
            let ring = boxed(Pt::default(), half(text, *height));
            vec![close(
                &ring.iter().map(|p| place(*p, *at, *rot, false)).collect(),
            )]
        }
    }
}
/// Lower and upper corner.
pub(crate) fn bounds<'a>(pts: impl Iterator<Item = &'a Pt>) -> Option<(Pt, Pt)> {
    pts.fold(None, |b, p| {
        let (lo, hi) = b.unwrap_or((*p, *p));
        let pick = |f: fn(Nm, Nm) -> Nm, q: Pt| Pt {
            x: f(q.x, p.x),
            y: f(q.y, p.y),
        };
        Some((pick(Nm::min, lo), pick(Nm::max, hi)))
    })
}
/// Is p inside the board? The edge segments may come in any order, so only crossings are counted.
fn on_board(p: Pt, edges: &[Shape]) -> bool {
    let crossed =
        |a: Pt, b: Pt| (a.y > p.y) != (b.y > p.y) && ((cross(a, b, p) > 0) == (b.y > a.y));
    let count = |s: &Shape| s.path.windows(2).filter(|w| crossed(w[0], w[1])).count();
    edges.is_empty() || edges.iter().map(count).sum::<usize>() % 2 == 1
}

/// Centre of every designator in board coordinates; the text is horizontal there. The first position that is free of
/// pads, part outlines, silkscreen, earlier designators and the board edge wins; if none is, the least crowded one.
pub fn designators(b: &Board) -> Vec<(FootprintId, Pt)> {
    // [front, back]
    let mut busy: [Busy; 2] = Default::default();
    let mut edges = Vec::new();
    let mut own = Vec::new();
    for d in &b.outline {
        edges.extend(trace(&d.kind).into_iter().map(|t| Shape::new(t, d.width)));
    }
    for d in b.drawings.values() {
        let shapes = trace(&d.kind).into_iter().map(|t| Shape::new(t, d.width));
        match d.layer {
            F_SILK => shapes.for_each(|s| busy[0].push(s)),
            B_SILK => shapes.for_each(|s| busy[1].push(s)),
            EDGE => edges.extend(shapes),
            _ => {}
        }
    }
    for (id, f) in &b.footprints {
        let mut body: Vec<Pt> = Vec::new();
        for pad in &f.footprint.pads {
            let mut ring: Vec<Pt> = outline(pad)
                .into_iter()
                .map(|p| place(p, pad.at, pad.rot, false))
                .collect();
            body.extend(&ring);
            ring.extend(ring.first().copied());
            for (side, set) in [[F_CU, F_MASK, F_PASTE], [B_CU, B_MASK, B_PASTE]]
                .iter()
                .enumerate()
            {
                if pad.drill.is_some() || pad.layers.iter().any(|l| set.contains(l)) {
                    let ring = ring.iter().map(|p| place(*p, f.at, f.rot, f.back));
                    busy[side ^ usize::from(f.back)].push(Shape::new(ring.collect(), Nm(0)));
                }
            }
        }
        for d in &f.footprint.drawings {
            let side = match d.layer {
                F_SILK | F_FAB => 0,
                B_SILK | B_FAB => 1,
                EDGE => 2,
                _ => continue,
            };
            let text = matches!(d.kind, DrawingKind::Text { .. });
            for t in trace(&d.kind) {
                if side == 0 && !text {
                    body.extend(&t);
                }
                let t = t.iter().map(|p| place(*p, f.at, f.rot, f.back)).collect();
                let shape = Shape::new(t, d.width);
                match side {
                    2 => edges.push(shape),
                    // Fab drawings only count as the body; their texts are not printed.
                    _ if [F_SILK, B_SILK].contains(&d.layer) => {
                        busy[side ^ usize::from(f.back)].push(shape)
                    }
                    _ => {}
                }
            }
        }
        // Turned with the part, so a part at 45 degrees does not claim the corners around it.
        let (lo, hi) = bounds(body.iter()).unwrap_or_default();
        let ring: Vec<Pt> = [lo, Pt { x: hi.x, y: lo.y }, hi, Pt { x: lo.x, y: hi.y }, lo]
            .iter()
            .map(|p| place(*p, f.at, f.rot, f.back))
            .collect();
        own.push((*id, f, bounds(ring.iter()).unwrap_or((f.at, f.at))));
        busy[usize::from(f.back)].push(Shape::new(ring, Nm(0)));
    }
    let mut out = Vec::new();
    for (id, f, (lo, hi)) in own {
        let half = half(&f.designator, HEIGHT);
        let mid = |a: Nm, b: Nm| a + Nm((b - a).0 / 2);
        let (x, y) = (mid(lo.x, hi.x), mid(lo.y, hi.y));
        let side = &mut busy[usize::from(f.back)];
        let mut best: Option<(usize, Pt)> = None;
        // The usual distance first, then closer, then further away.
        'search: for gap in [400_000, 200_000, 900_000, 1_600_000, 2_600_000].map(Nm) {
            let (left, right) = (lo.x - half.x - gap, hi.x + half.x + gap);
            let (top, bottom) = (lo.y - half.y - gap, hi.y + half.y + gap);
            let (from, to) = (lo.x + half.x, hi.x - half.x);
            for (x, y) in [
                (x, top),
                (x, bottom),
                (right, y),
                (left, y),
                (from, top),
                (to, top),
                (from, bottom),
                (to, bottom),
                (right, top),
                (left, top),
                (right, bottom),
                (left, bottom),
            ] {
                let at = Pt { x, y };
                let text = boxed(at, half);
                let off = !on_board(at, &edges) || edges.iter().any(|e| e.near(&text));
                // Text over the edge is cut away, so it is worse than any crowding.
                let bad = side.hits(&text) + if off { side.all.len() + 1 } else { 0 };
                if best.is_none_or(|(least, _)| bad < least) {
                    best = Some((bad, at));
                }
                if bad == 0 {
                    break 'search;
                }
            }
        }
        let at = best.map_or(f.at, |(_, at)| at);
        side.push(Shape::new(boxed(at, half).to_vec(), Nm(0)));
        out.push((id, at));
    }
    out
}
