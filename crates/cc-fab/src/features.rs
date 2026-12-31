//! What is on each layer and which holes the board has: the one list behind every manufacturing format.
use crate::common::{centre, opening, outline};
use crate::{Art, HAIRLINE, is_fitted, opens, span};
use cc_geom::{cross, place};
use cc_model::*;
use std::borrow::Cow;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Owner {
    /// The pad with this index.
    Pin(FootprintId, usize),
    Via(ViaId),
    Track(TrackId),
    Zone(ZoneId, usize),
    Drawing,
}
#[derive(Clone)]
pub(crate) enum Shape<'a> {
    Fill(&'a Poly),
    /// The pen of a drawing, or a disc.
    Drawing(&'a Drawing),
    Track(&'a Track),
    /// The pad has the size it needs on this layer.
    Pad(&'a Placed, Cow<'a, Pad>),
    Via(&'a Via),
}
pub(crate) struct Feature<'a> {
    pub net: Option<&'a str>,
    /// `false` clears what the features before it have drawn.
    pub dark: bool,
    pub owner: Owner,
    pub shape: Shape<'a>,
}
fn name(n: &Option<NetName>) -> Option<&str> {
    n.as_ref().map(|n| n.0.as_str()).filter(|n| !n.is_empty())
}
pub(crate) fn pad_net<'a>(f: &'a Placed, pad: &Pad) -> Option<&'a str> {
    let net = f.nets.get(&pad.number)?;
    Some(net.0.as_str()).filter(|n| !n.is_empty())
}
/// Does the via leave an opening on this mask layer?
pub(crate) fn opened(b: &Board, v: &Via, mask: LayerId) -> bool {
    let [front, back] = b.via(v).open;
    mask == F_MASK && front || mask == B_MASK && back
}
pub(crate) fn features<'a>(
    art: &'a Art<'a>,
    absent: &BTreeSet<SymbolId>,
    layer: LayerId,
) -> Result<Vec<Feature<'a>>, String> {
    let b = art.b;
    let mut out = Vec::new();
    let mut add = |net, dark, owner, shape| {
        out.push(Feature {
            net,
            dark,
            owner,
            shape,
        });
    };
    for (id, z) in b.zones.iter().filter(|(_, z)| !z.keepout) {
        for (i, q) in z.fill.get(&layer).into_iter().flatten().enumerate() {
            add(name(&z.net), true, Owner::Zone(*id, i), Shape::Fill(q));
        }
    }
    for d in art.drawings.iter().filter(|d| d.layer == layer) {
        if let DrawingKind::Poly(q) = &d.kind {
            add(None, true, Owner::Drawing, Shape::Fill(q));
            if d.width.0 <= 0 {
                continue;
            }
        }
        add(None, true, Owner::Drawing, Shape::Drawing(d));
    }
    for (id, t) in b.tracks.iter().filter(|(_, t)| t.layer == layer) {
        add(name(&t.net), true, Owner::Track(*id), Shape::Track(t));
    }
    // No paste for a part that is not fitted.
    let paste = [F_PASTE, B_PASTE].contains(&layer);
    let mut pads = |on: LayerId, dark: bool| {
        for (id, f) in &b.footprints {
            if paste && !is_fitted(f, absent) {
                continue;
            }
            for (i, pad) in f.footprint.pads.iter().enumerate() {
                if !opens(pad, f, on, &art.copper) {
                    continue;
                }
                for shape in opening(pad, on) {
                    let net = pad_net(f, pad).filter(|_| dark);
                    add(net, dark, Owner::Pin(*id, i), Shape::Pad(f, shape));
                }
            }
        }
        for (id, v) in b.vias.iter().filter(|(_, v)| opened(b, v, on)) {
            let net = name(&v.net).filter(|_| dark);
            add(net, dark, Owner::Via(*id), Shape::Via(v));
        }
    };
    pads(layer, true);
    // Silkscreen is not printed on mask openings: the openings are cleared last.
    match layer {
        F_SILK => pads(F_MASK, false),
        B_SILK => pads(B_MASK, false),
        _ => {}
    }
    if let Some(i) = art.copper.iter().position(|c| *c == layer) {
        for (id, v) in &b.vias {
            let (from, to) = span(v, &art.copper)?;
            if (from..=to).contains(&i) {
                add(name(&v.net), true, Owner::Via(*id), Shape::Via(v));
            }
        }
    }
    Ok(out)
}

/// A shape around its own centre, y pointing down.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Symbol {
    Round(Nm),
    Rect(Nm, Nm),
    Oval(Nm, Nm),
    RoundRect(Nm, Nm, Nm),
    Poly(Vec<Pt>),
}
pub(crate) enum Primitive<'a> {
    /// The angle is counterclockwise on the board, seen from the top.
    Flash(Symbol, Pt, Angle),
    Line(Pt, Pt, Nm),
    Arc {
        a: Pt,
        b: Pt,
        centre: Pt,
        clockwise: bool,
        width: Nm,
    },
    Fill(&'a Poly),
}
/// The pad as it lies on the board: a pad on the back is mirrored, which only a polygon shows.
pub(crate) fn symbol(pad: &Pad, back: bool) -> Option<Symbol> {
    let (w, h) = (pad.size.x, pad.size.y);
    if let PadShape::Polygon(p) = &pad.shape {
        let turn = |q: &Pt| place(*q, Pt::default(), Angle(0), back);
        return (p.len() > 2).then(|| Symbol::Poly(p.iter().map(turn).collect()));
    }
    if w.0 <= 0 || h.0 <= 0 {
        return None;
    }
    let small = Nm(w.min(h).0 / 2);
    let radius = match pad.shape {
        PadShape::Rect => Nm(0),
        PadShape::RoundRect { radius } => radius.clamp(Nm(0), small),
        _ => small,
    };
    Some(if radius.0 == 0 {
        Symbol::Rect(w, h)
    } else if radius < small {
        Symbol::RoundRect(w, h, radius)
    } else if w == h {
        Symbol::Round(w)
    } else {
        Symbol::Oval(w, h)
    })
}
/// Counterclockwise, seen from the top, 0 to 360 degrees.
pub(crate) fn pad_angle(f: &Placed, pad: &Pad) -> Angle {
    let own = i64::from(pad.rot.0) * if f.back { -1 } else { 1 };
    Angle((i64::from(f.rot.0) + own).rem_euclid(360_000) as i32)
}
/// From the pad's own coordinates to the board.
pub(crate) fn on_board(f: &Placed, pad: &Pad, p: Pt) -> Pt {
    place(place(p, pad.at, pad.rot, false), f.at, f.rot, f.back)
}
pub(crate) fn segment(s: &Seg, width: Nm) -> Primitive<'static> {
    let width = if width.0 > 0 { width } else { HAIRLINE };
    match s {
        Seg::Line { a, b } => Primitive::Line(*a, *b, width),
        Seg::Arc { a, mid, b } => match centre(*a, *mid, *b) {
            None => Primitive::Line(*a, *b, width),
            Some(centre) => Primitive::Arc {
                a: *a,
                b: *b,
                centre,
                clockwise: cross(*a, *mid, *b) > 0,
                width,
            },
        },
    }
}
/// The upper and the lower half.
pub(crate) fn halves(c: Pt, r: Nm) -> [Seg; 2] {
    let (x, y) = (Pt { x: r, y: Nm(0) }, Pt { x: Nm(0), y: r });
    let half = |a, mid, b| Seg::Arc { a, mid, b };
    [half(c - x, c - y, c + x), half(c + x, c + y, c - x)]
}
pub(crate) fn sides(ring: &[Pt]) -> impl Iterator<Item = Seg> + '_ {
    let next = ring.iter().cycle().skip(1);
    ring.iter()
        .zip(next)
        .map(|(a, b)| Seg::Line { a: *a, b: *b })
}
impl<'a> Feature<'a> {
    pub fn primitives(&self) -> Vec<Primitive<'a>> {
        match &self.shape {
            Shape::Fill(q) if q.outer.len() < 3 => vec![],
            Shape::Fill(q) => vec![Primitive::Fill(q)],
            Shape::Track(t) => vec![segment(&t.seg, t.width)],
            Shape::Via(v) => vec![Primitive::Flash(Symbol::Round(v.size), v.at, Angle(0))],
            Shape::Pad(f, pad) => symbol(pad, f.back)
                .map(|s| Primitive::Flash(s, on_board(f, pad, Pt::default()), pad_angle(f, pad)))
                .into_iter()
                .collect(),
            Shape::Drawing(d) => match &d.kind {
                DrawingKind::Seg(s) => vec![segment(s, d.width)],
                DrawingKind::Circle { c, r } if d.width.0 <= 0 && d.layer != EDGE => {
                    let round = Symbol::Round(Nm(r.0.saturating_mul(2)));
                    vec![Primitive::Flash(round, *c, Angle(0))]
                }
                DrawingKind::Circle { c, r } => {
                    halves(*c, *r).iter().map(|s| segment(s, d.width)).collect()
                }
                DrawingKind::Poly(q) => std::iter::once(&q.outer)
                    .chain(&q.holes)
                    .flat_map(|r| sides(r))
                    .map(|s| segment(&s, d.width))
                    .collect(),
                // `Art` has turned text into lines.
                DrawingKind::Text { .. } => vec![],
            },
        }
    }
}

pub(crate) struct Hole<'a> {
    pub net: Option<&'a str>,
    pub owner: Owner,
    pub plated: bool,
    /// First and last copper layer, counted from 0 at the top.
    pub from: usize,
    pub to: usize,
    pub tool: Nm,
    /// Both ends of the tool's way; the same point for a round hole.
    pub a: Pt,
    pub b: Pt,
}
pub(crate) fn holes<'a>(b: &'a Board, copper: &[LayerId]) -> Result<Vec<Hole<'a>>, String> {
    let mut out = Vec::new();
    for (id, v) in &b.vias {
        let (from, to) = span(v, copper)?;
        out.push(Hole {
            net: name(&v.net),
            owner: Owner::Via(*id),
            plated: true,
            from,
            to,
            tool: v.drill,
            a: v.at,
            b: v.at,
        });
    }
    for (id, f) in &b.footprints {
        for (i, pad) in f.footprint.pads.iter().enumerate() {
            let Some(d) = &pad.drill else { continue };
            let tool = d.size.x.min(d.size.y);
            let half = Pt {
                x: Nm((d.size.x - tool).0 / 2),
                y: Nm((d.size.y - tool).0 / 2),
            };
            out.push(Hole {
                net: pad_net(f, pad),
                owner: Owner::Pin(*id, i),
                plated: d.plated,
                from: 0,
                to: copper.len().saturating_sub(1),
                tool,
                a: on_board(f, pad, Pt::default() - half),
                b: on_board(f, pad, half),
            });
        }
    }
    if out.iter().any(|h| h.tool.0 <= 0) {
        return Err("drill diameter is zero or negative".into());
    }
    Ok(out)
}
/// Size of the pad's box in its own coordinates.
pub(crate) fn pad_size(pad: &Pad) -> Pt {
    let ring = outline(pad);
    crate::common::bounds(ring.iter()).map_or(pad.size, |(lo, hi)| hi - lo)
}
