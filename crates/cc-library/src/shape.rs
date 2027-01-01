//! Outlines of footprints and the plain symbol for one; shared by the wizard, the checks and the part editor.
use cc_geom::place;
use cc_model::*;

pub const F_COURTYARD: LayerId = LayerId(47);
pub const B_COURTYARD: LayerId = LayerId(46);
pub const F_FAB: LayerId = LayerId(49);
/// Schematic grid (50 mil); pins stay on it.
pub const GRID: i64 = 1_270_000;
const LINE: Nm = Nm(150_000);

/// The corners around a pad.
pub fn pad_ring(p: &Pad) -> Vec<Pt> {
    let (w, h) = (p.size.x.0 / 2, p.size.y.0 / 2);
    let ring = match &p.shape {
        PadShape::Polygon(v) => v.clone(),
        _ => [(-w, -h), (w, -h), (w, h), (-w, h)]
            .map(|(x, y)| Pt::new(x, y))
            .to_vec(),
    };
    ring.into_iter()
        .map(|q| place(q, p.at, p.rot, false))
        .collect()
}
/// The box around a pad.
pub fn pad_box(p: &Pad) -> (Pt, Pt) {
    bounds(&pad_ring(p)).unwrap_or((p.at, p.at))
}
pub fn bounds(v: &[Pt]) -> Option<(Pt, Pt)> {
    let (x, y) = (v.iter().map(|p| p.x), v.iter().map(|p| p.y));
    let lo = Pt {
        x: x.clone().min()?,
        y: y.clone().min()?,
    };
    let hi = Pt {
        x: x.max()?,
        y: y.max()?,
    };
    Some((lo, hi))
}
/// Points that surround a drawing.
pub fn points(kind: &DrawingKind) -> Vec<Pt> {
    match kind {
        DrawingKind::Seg(Seg::Line { a, b }) => vec![*a, *b],
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => vec![*a, *mid, *b],
        DrawingKind::Circle { c, r } => {
            let r = Pt { x: *r, y: *r };
            vec![*c - r, *c + r]
        }
        DrawingKind::Poly(q) => q.outer.clone(),
        DrawingKind::Text {
            at, text, height, ..
        } => {
            let half = Pt::new(height.0 * text.chars().count() as i64 / 3, height.0 / 2);
            vec![*at - half, *at + half]
        }
    }
}
/// The four sides of a rectangle.
fn sides(a: Pt, b: Pt) -> [DrawingKind; 4] {
    let (c, d) = (Pt { x: b.x, y: a.y }, Pt { x: a.x, y: b.y });
    [(a, c), (c, b), (b, d), (d, a)].map(|(a, b)| DrawingKind::Seg(Seg::Line { a, b }))
}
/// Replaces the courtyard with a rectangle around pads and body. `false`: there is nothing to surround.
pub fn courtyard(f: &mut Footprint, excess: Nm) -> bool {
    f.drawings.retain(|d| d.layer != F_COURTYARD);
    let mut around: Vec<Pt> = f.pads.iter().flat_map(pad_ring).collect();
    let body = f.drawings.iter().filter(|d| d.layer == F_FAB);
    around.extend(body.flat_map(|d| points(&d.kind)));
    let Some((lo, hi)) = bounds(&around) else {
        return false;
    };
    // Outwards to 0.01 mm.
    let down = |v: Nm| (v.0 - excess.0).div_euclid(10_000) * 10_000;
    let up = |v: Nm| -((-v.0 - excess.0).div_euclid(10_000) * 10_000);
    let (a, b) = (Pt::new(down(lo.x), down(lo.y)), Pt::new(up(hi.x), up(hi.y)));
    f.drawings.extend(sides(a, b).map(|kind| Drawing {
        layer: F_COURTYARD,
        width: Nm(50_000),
        kind,
    }));
    true
}
/// The row of a ball grid: A to Y without I, O, Q, S, X and Z, then AA.
pub fn ball_row(mut n: u32) -> String {
    const LETTERS: &[u8; 20] = b"ABCDEFGHJKLMNPRTUVWY";
    let mut out = Vec::new();
    loop {
        out.push(char::from(LETTERS[(n % 20) as usize]));
        if n < 20 {
            break;
        }
        n = n / 20 - 1;
    }
    out.iter().rev().collect()
}
/// A box with a pin for every pad, numbered down the left side and up the right one: the symbol to start from.
pub fn box_symbol(part: &mut Part) {
    let mut numbers: Vec<String> = Vec::new();
    for pad in part.footprint.iter().flat_map(|f| &f.pads) {
        if !pad.number.is_empty() && !numbers.contains(&pad.number) {
            numbers.push(pad.number.clone());
        }
    }
    let (n, left) = (numbers.len() as i64, numbers.len().div_ceil(2) as i64);
    if n == 0 {
        return;
    }
    let mut draw = |kind| {
        part.drawings.push(Drawing {
            layer: LayerId::default(),
            width: LINE,
            kind,
        });
    };
    for (i, number) in (0..n).zip(numbers) {
        let right = i >= left;
        let row = if right { n - 1 - i } else { i };
        let (y, side) = ((2 * row + 1 - left) * GRID, if right { 1 } else { -1 });
        let at = Pt::new(6 * GRID * side, y);
        draw(DrawingKind::Seg(Seg::Line {
            a: Pt::new(4 * GRID * side, y),
            b: at,
        }));
        part.pins.push(Pin {
            unit: 0,
            hidden: false,
            name: number.clone(),
            number,
            at,
            dir: Angle(if right { 0 } else { 180_000 }),
            kind: PinKind::Passive,
        });
    }
    let (w, h) = (4 * GRID, left * GRID);
    draw(DrawingKind::Poly(Poly {
        outer: [(-w, -h), (w, -h), (w, h), (-w, h)]
            .map(|(x, y)| Pt::new(x, y))
            .to_vec(),
        holes: Vec::new(),
    }));
}
/// The same drawing somewhere else.
pub(crate) fn moved(kind: &DrawingKind, by: Pt) -> DrawingKind {
    let mut kind = kind.clone();
    match &mut kind {
        DrawingKind::Seg(Seg::Line { a, b }) => (*a, *b) = (*a + by, *b + by),
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => {
            (*a, *mid, *b) = (*a + by, *mid + by, *b + by);
        }
        DrawingKind::Circle { c, .. } => *c = *c + by,
        DrawingKind::Poly(q) => {
            let holes = q.holes.iter_mut().flatten();
            q.outer.iter_mut().chain(holes).for_each(|p| *p = *p + by);
        }
        DrawingKind::Text { at, .. } => *at = *at + by,
    }
    kind
}
