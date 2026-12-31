//! Snapping, bounds, hit testing and the live preview of a move. No drawing.
use super::GRID;
use super::labels::Scene;
use cc_geom::{dist, dist_pt_seg, place, segments_touch, strictly_inside};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Area = (Pt, Pt);

pub(super) fn snap(p: Pt) -> Pt {
    let r = |v: i64| (v as f64 / GRID as f64).round() as i64 * GRID;
    Pt::new(r(p.x.0), r(p.y.0))
}
/// Every point a wire can attach to: symbol pins and the ports of child sheets.
pub(super) fn pins<'a>(p: &'a Project, sheet: &'a Sheet) -> impl Iterator<Item = Pt> + 'a {
    sheet
        .symbols
        .values()
        .flat_map(move |s| {
            let part = p.shown_part(s);
            let pins = part.iter().flat_map(|q| &q.pins);
            pins.map(|n| place(n.at, s.at, s.rot, s.mirror))
                .collect::<Vec<_>>()
        })
        .chain(
            sheet
                .children
                .iter()
                .flat_map(|c| c.ports.iter().map(|q| q.1)),
        )
}
/// A nearby pin first, then a nearby horizontal/vertical wire, otherwise the grid.
pub(super) fn snap_connect(p: &Project, sheet: &Sheet, at: Pt, tol: f64) -> Pt {
    let near = pins(p, sheet)
        .filter(|q| dist(*q, at) <= tol)
        .min_by(|a, b| dist(*a, at).total_cmp(&dist(*b, at)));
    if let Some(q) = near {
        return q;
    }
    let mut g = snap(at);
    for s in sheet.wires.values().flat_map(|w| w.path.windows(2)) {
        let (a, b) = (s[0], s[1]);
        if dist_pt_seg(at, a, b) <= tol {
            if a.x == b.x {
                g = Pt {
                    x: a.x,
                    y: g.y.clamp(a.y.min(b.y), a.y.max(b.y)),
                };
                break;
            } else if a.y == b.y {
                g = Pt {
                    x: g.x.clamp(a.x.min(b.x), a.x.max(b.x)),
                    y: a.y,
                };
                break;
            }
        }
    }
    g
}
pub(super) fn connects(p: &Project, sheet: &Sheet, at: Pt) -> bool {
    pins(p, sheet).any(|q| q == at)
        || sheet.wires.values().any(|w| {
            w.path.contains(&at) || w.path.windows(2).any(|s| strictly_inside(at, s[0], s[1]))
        })
}
pub(super) fn push_l(path: &mut Vec<Pt>, to: Pt) {
    if let Some(&a) = path.last() {
        let corner = Pt { x: to.x, y: a.y };
        if corner != a && corner != to {
            path.push(corner);
        }
    }
    if path.last() != Some(&to) {
        path.push(to);
    }
}
/// Goes on to `to` around bodies and past what must not be touched; `flip` is one plain corner, the other way round.
pub(super) fn push_way(
    p: &Project,
    (id, sheet): (SheetId, &Sheet),
    path: &mut Vec<Pt>,
    to: Pt,
    flip: bool,
) {
    let from = path.last().copied().filter(|_| !flip);
    match from.and_then(|a| cc_net::route_wire(p, id, a, to, &BTreeSet::new())) {
        Some(way) => path.extend(way.into_iter().skip(1)),
        None => push_bend(p, sheet, path, to, flip),
    }
}
/// `push_l` with the corner that touches fewer foreign pins, wire ends and bodies; `flip` takes the other one.
fn push_bend(p: &Project, sheet: &Sheet, path: &mut Vec<Pt>, to: Pt, flip: bool) {
    let Some(&a) = path.last() else {
        return push_l(path, to);
    };
    let corners = [Pt { x: to.x, y: a.y }, Pt { x: a.x, y: to.y }];
    let cost = |c: &Pt| {
        let ends = sheet.wires.values().flat_map(|w| w.path.iter().copied());
        let on = |q: &Pt| q == c || strictly_inside(*q, a, *c) || strictly_inside(*q, *c, to);
        let own = |q: &Pt| *q == a || *q == to;
        let touched = pins(p, sheet).chain(ends).filter(|q| !own(q) && on(q));
        let legs = [bounds([a, *c]), bounds([*c, to])];
        let bodies = sheet.symbols.values().filter(|y| {
            let body = symbol_box(p, y);
            legs.iter().flatten().any(|l| overlap(*l, body))
        });
        (touched.count(), bodies.count())
    };
    let other = (cost(&corners[1]) < cost(&corners[0])) != flip;
    let corner = corners[usize::from(other)];
    if corner != a && corner != to {
        path.push(corner);
    }
    if a != to {
        path.push(to);
    }
}
pub(super) fn drawing_points<'a>(drawings: impl IntoIterator<Item = &'a Drawing>) -> Vec<Pt> {
    let mut v = Vec::new();
    for d in drawings {
        match &d.kind {
            DrawingKind::Seg(Seg::Line { a, b }) => v.extend([*a, *b]),
            DrawingKind::Seg(Seg::Arc { a, mid, b }) => v.extend([*a, *mid, *b]),
            DrawingKind::Circle { c, r } => {
                v.extend([*c - Pt { x: *r, y: *r }, *c + Pt { x: *r, y: *r }]);
            }
            DrawingKind::Poly(q) => v.extend(&q.outer),
            DrawingKind::Text { at, .. } => v.push(*at),
        }
    }
    v
}
pub(super) fn part_points(part: &Part) -> Vec<Pt> {
    let mut v = drawing_points(&part.drawings);
    v.extend(part.pins.iter().map(|n| n.at));
    v
}
pub(super) fn bounds(v: impl IntoIterator<Item = Pt>) -> Option<Area> {
    v.into_iter().fold(None, |r, p| {
        let (a, b) = r.unwrap_or((p, p));
        Some((
            Pt {
                x: a.x.min(p.x),
                y: a.y.min(p.y),
            },
            Pt {
                x: b.x.max(p.x),
                y: b.y.max(p.y),
            },
        ))
    })
}
pub(super) fn symbol_box(p: &Project, s: &Symbol) -> Area {
    points_box(
        p.shown_part(s).map(|q| part_points(&q)).unwrap_or_default(),
        s,
    )
}
/// The box around points of the symbol's part, on the sheet.
pub(super) fn points_box(v: Vec<Pt>, s: &Symbol) -> Area {
    bounds(v.into_iter().map(|q| place(q, s.at, s.rot, s.mirror))).unwrap_or((s.at, s.at))
}
/// The child sheet whose box holds the point, or nearly so.
pub(super) fn child_at(sheet: &Sheet, at: Pt, tol: f64) -> Option<&SheetRef> {
    let t = Pt::new(tol as i64, tol as i64);
    sheet
        .children
        .iter()
        .find(|c| overlap((at - t, at + t), (c.at, c.at + c.size)))
}
/// The closest point on the edge of the box; along the edge it is on the grid.
pub(super) fn edge(c: &SheetRef, at: Pt) -> Pt {
    let (a, b) = (c.at, c.at + c.size);
    let g = snap(at);
    let q = Pt {
        x: Nm(g.x.0.max(a.x.0).min(b.x.0)),
        y: Nm(g.y.0.max(a.y.0).min(b.y.0)),
    };
    let sides = [
        ((at.x - a.x).0.abs(), Pt { x: a.x, y: q.y }),
        ((b.x - at.x).0.abs(), Pt { x: b.x, y: q.y }),
        ((at.y - a.y).0.abs(), Pt { x: q.x, y: a.y }),
        ((b.y - at.y).0.abs(), Pt { x: q.x, y: b.y }),
    ];
    sides.into_iter().min_by_key(|s| s.0).map_or(q, |s| s.1)
}
pub(super) fn overlap(a: Area, b: Area) -> bool {
    a.0.x < b.1.x && b.0.x < a.1.x && a.0.y < b.1.y && b.0.y < a.1.y
}

/// The sheet's items, moved as they will be after the drag. Wires attached to a moving pin follow it.
pub(super) fn moved(p: &Project, sheet: &Sheet, items: &BTreeSet<Item>, by: Pt) -> Sheet {
    let mut out = sheet.clone();
    let (mut symbols, mut wires, mut tips) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for item in items {
        match item {
            Item::Symbol(_, id) => {
                if let Some(y) = out.symbols.get_mut(id) {
                    y.at = y.at + by;
                    symbols.insert(*id);
                }
            }
            Item::Wire(_, id) => {
                wires.insert(*id);
            }
            Item::Shape(_, id) => {
                if let Some(d) = out.shapes.get_mut(id) {
                    shift(&mut d.kind, by);
                }
            }
            Item::Sheet(_, id) => {
                for c in out.children.iter_mut().filter(|c| c.sheet == *id) {
                    c.at = c.at + by;
                    c.ports.iter_mut().for_each(|q| q.1 = q.1 + by);
                }
            }
            _ => {}
        }
    }
    for y in symbols.iter().filter_map(|id| sheet.symbols.get(id)) {
        let part = p.shown_part(y);
        let pins = part.iter().flat_map(|q| &q.pins);
        tips.extend(pins.map(|n| place(n.at, y.at, y.rot, y.mirror)));
    }
    for q in out.no_connects.iter_mut().filter(|q| tips.contains(q)) {
        *q = *q + by;
    }
    let old = wires.iter().filter_map(|id| sheet.wires.get(id));
    let old: Vec<_> = old.flat_map(|w| w.path.windows(2)).collect();
    let on = |q: &Pt| {
        let hit = |s: &&[Pt]| *q == s[0] || *q == s[1] || strictly_inside(*q, s[0], s[1]);
        old.iter().any(hit)
    };
    for q in out.junctions.iter_mut().filter(|q| on(q)) {
        *q = *q + by;
    }
    for (id, w) in &mut out.wires {
        let (Some(&a), Some(&b)) = (w.path.first(), w.path.last()) else {
            continue;
        };
        let follows = |r: &Option<PinRef>, at: &Pt| {
            r.as_ref().is_some_and(|r| symbols.contains(&r.symbol)) || tips.contains(at)
        };
        let ends = (follows(&w.from, &a), follows(&w.to, &b));
        if wires.contains(id) || ends == (true, true) {
            w.path.iter_mut().for_each(|q| *q = *q + by);
        } else if ends != (false, false) {
            w.path = vec![if ends.0 { a + by } else { a }];
            push_l(&mut w.path, if ends.1 { b + by } else { b });
        }
    }
    out
}
pub(super) fn shift(k: &mut DrawingKind, by: Pt) {
    match k {
        DrawingKind::Seg(Seg::Line { a, b }) => (*a, *b) = (*a + by, *b + by),
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => {
            (*a, *mid, *b) = (*a + by, *mid + by, *b + by);
        }
        DrawingKind::Circle { c, .. } => *c = *c + by,
        DrawingKind::Poly(q) => {
            let all = q.outer.iter_mut().chain(q.holes.iter_mut().flatten());
            all.for_each(|q| *q = *q + by);
        }
        DrawingKind::Text { at, .. } => *at = *at + by,
    }
}
/// A point that a drag keeps on the grid.
pub(super) fn anchor(sheet: &Sheet, item: &Item) -> Option<Pt> {
    match item {
        Item::Symbol(_, id) => Some(sheet.symbols.get(id)?.at),
        Item::Wire(_, id) => sheet.wires.get(id)?.path.first().copied(),
        Item::Sheet(_, id) => sheet.children.iter().find(|c| c.sheet == *id).map(|c| c.at),
        Item::Shape(_, id) => drawing_points([sheet.shapes.get(id)?]).first().copied(),
        _ => None,
    }
}
fn holds((a, b): Area, q: Pt) -> bool {
    (a.x..=b.x).contains(&q.x) && (a.y..=b.y).contains(&q.y)
}
/// Line pieces of a drawing; arcs and circles become short straight pieces.
pub(super) fn strokes(k: &DrawingKind) -> Vec<(Pt, Pt)> {
    let chain = |v: &[Pt]| v.windows(2).map(|s| (s[0], s[1])).collect();
    match k {
        DrawingKind::Seg(Seg::Line { a, b }) => vec![(*a, *b)],
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => chain(&[*a, *mid, *b]),
        DrawingKind::Circle { c, r } => {
            let ring: Vec<Pt> = (0..=24)
                .map(|i| {
                    let (s, k) = (f64::from(i) * std::f64::consts::TAU / 24.0).sin_cos();
                    let r = r.0 as f64;
                    *c + Pt::new((r * k).round() as i64, (r * s).round() as i64)
                })
                .collect();
            chain(&ring)
        }
        DrawingKind::Poly(q) => {
            let ring: Vec<Pt> = q.outer.iter().chain(q.outer.first()).copied().collect();
            chain(&ring)
        }
        DrawingKind::Text { .. } => vec![],
    }
}
/// The smallest symbol, then the nearest wire or shape, then a child sheet.
pub(super) fn hit(sheet: &Sheet, c: &Scene, id: SheetId, at: Pt, tol: f64) -> Option<Item> {
    let t = Pt::new(tol as i64, tol as i64);
    let near = |(a, b): Area| holds((a - t, b + t), at);
    let size = |(a, b): Area| dist(a, b);
    let small = |v: &mut dyn Iterator<Item = (Item, Area)>| {
        v.filter(|x| near(x.1))
            .min_by(|a, b| size(a.1).total_cmp(&size(b.1)))
            .map(|x| x.0)
    };
    let mut symbols = c.boxes.iter().map(|(k, r)| (Item::Symbol(id, *k), *r));
    let mut texts = c.texts.iter().map(|(k, r)| (Item::Shape(id, *k), *r));
    let wires = sheet.wires.iter().flat_map(|(k, w)| {
        let far = move |s: &[Pt]| dist_pt_seg(at, s[0], s[1]);
        w.path.windows(2).map(move |s| (Item::Wire(id, *k), far(s)))
    });
    let shapes = sheet.shapes.iter().flat_map(|(k, d)| {
        let lines = strokes(&d.kind).into_iter();
        lines.map(move |s| (Item::Shape(id, *k), dist_pt_seg(at, s.0, s.1)))
    });
    small(&mut symbols)
        .or_else(|| {
            wires
                .chain(shapes)
                .filter(|x| x.1 <= tol)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|x| x.0)
        })
        .or_else(|| small(&mut texts))
        .or_else(|| child_at(sheet, at, tol).map(|c| Item::Sheet(id, c.sheet)))
}
/// What a rubber band from `a` to `b` selects: drawn to the right only what is completely inside, drawn to the
/// left everything it touches.
pub(super) fn banded(sheet: &Sheet, c: &Scene, id: SheetId, a: Pt, b: Pt) -> Vec<Item> {
    let Some(r) = bounds([a, b]) else {
        return Vec::new();
    };
    let whole = b.x >= a.x;
    let corners = [
        r.0,
        Pt { x: r.1.x, y: r.0.y },
        r.1,
        Pt { x: r.0.x, y: r.1.y },
    ];
    let line = |s: &(Pt, Pt)| {
        let edge = |i: usize| segments_touch(s.0, s.1, corners[i], corners[(i + 1) % 4]);
        if whole {
            holds(r, s.0) && holds(r, s.1)
        } else {
            holds(r, s.0) || (0..4).any(edge)
        }
    };
    let area = |x: Area| {
        if whole {
            holds(r, x.0) && holds(r, x.1)
        } else {
            overlap(r, x)
        }
    };
    let lines = |v: &[(Pt, Pt)]| {
        !v.is_empty()
            && if whole {
                v.iter().all(line)
            } else {
                v.iter().any(line)
            }
    };
    let symbols = c.boxes.iter().filter(|x| area(x.1));
    let wires = sheet.wires.iter().filter(|(_, w)| {
        let v: Vec<_> = w.path.windows(2).map(|s| (s[0], s[1])).collect();
        lines(&v)
    });
    let shapes = sheet
        .shapes
        .iter()
        .filter(|(_, d)| lines(&strokes(&d.kind)));
    let texts = c.texts.iter().filter(|x| area(x.1));
    let children = sheet
        .children
        .iter()
        .filter(|c| area((c.at, c.at + c.size)));
    symbols
        .map(|x| Item::Symbol(id, x.0))
        .chain(wires.map(|x| Item::Wire(id, *x.0)))
        .chain(shapes.map(|x| Item::Shape(id, *x.0)))
        .chain(texts.map(|x| Item::Shape(id, x.0)))
        .chain(children.map(|c| Item::Sheet(id, c.sheet)))
        .collect()
}
/// Everything on the sheet that can be selected.
pub fn all_items(id: SheetId, sheet: &Sheet) -> Vec<Item> {
    let symbols = sheet.symbols.keys().map(|k| Item::Symbol(id, *k));
    let wires = sheet.wires.keys().map(|k| Item::Wire(id, *k));
    let shapes = sheet.shapes.keys().map(|k| Item::Shape(id, *k));
    let children = sheet.children.iter().map(|c| Item::Sheet(id, c.sheet));
    symbols.chain(wires).chain(shapes).chain(children).collect()
}
/// Points that need a junction dot (three or more ends meet, or placed by hand) and pins that nothing touches.
pub(super) fn joints(p: &Project, sheet: &Sheet) -> (Vec<Pt>, Vec<Pt>) {
    let mut n: BTreeMap<Pt, usize> = BTreeMap::new();
    for q in pins(p, sheet) {
        *n.entry(q).or_default() += 1;
    }
    for w in sheet.wires.values() {
        for (i, q) in w.path.iter().enumerate() {
            let end = i == 0 || i + 1 == w.path.len();
            *n.entry(*q).or_default() += if end { 1 } else { 2 };
        }
    }
    let points: Vec<Pt> = n.keys().copied().collect();
    let mut rows: Vec<Pt> = points.clone();
    rows.sort_by_key(|q| (q.y, q.x));
    for s in sheet.wires.values().flat_map(|w| w.path.windows(2)) {
        let Some((a, b)) = bounds([s[0], s[1]]) else {
            continue;
        };
        // Only the points in the segment's own row or column are looked at.
        let near = if a.y == b.y {
            let from = rows.partition_point(|q| (q.y, q.x) < (a.y, a.x));
            let to = rows.partition_point(|q| (q.y, q.x) <= (b.y, b.x));
            &rows[from..to]
        } else {
            let from = points.partition_point(|q| q.x < a.x);
            let to = points.partition_point(|q| q.x <= b.x);
            &points[from..to]
        };
        for q in near.iter().filter(|q| strictly_inside(**q, s[0], s[1])) {
            *n.entry(*q).or_default() += 2;
        }
    }
    let mut dots: Vec<Pt> = n.iter().filter(|x| *x.1 >= 3).map(|x| *x.0).collect();
    dots.extend(&sheet.junctions);
    let mut marked: BTreeSet<Pt> = sheet.no_connects.iter().copied().collect();
    // Nothing shows that a hidden pin is there, so nothing says that it is open.
    for y in sheet.symbols.values() {
        let part = p.shown_part(y);
        let hidden = part.iter().flat_map(|q| &q.pins).filter(|n| n.hidden);
        marked.extend(hidden.map(|n| place(n.at, y.at, y.rot, y.mirror)));
    }
    let open = pins(p, sheet).filter(|q| n.get(q) == Some(&1) && !marked.contains(q));
    (dots, open.collect())
}
/// The drawing frame, from the origin to the paper's far corner.
pub(super) fn paper_area(paper: &str) -> Option<Area> {
    Some((Pt::default(), cc_model::paper_size(paper)?))
}
