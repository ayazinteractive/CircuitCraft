//! Dimensions: ordinary drawings that are made again when what they measure moves.
use crate::run::{Res, bad, board, board_mut, params};
use cc_geom::{dist, place};
use cc_model::*;
use serde_json::{Value, json};
use std::sync::Arc;

const LINE: Nm = Nm(100_000);
/// Where `Dwgs.User` is in KiCad's numbering, which ours follows.
const DRAWINGS: LayerId = LayerId(40);
/// An end this close to the middle of something is on it: grids and turned parts round.
const NEAR: f64 = 10_000.0;
params! {
    DimensionP { kind: DimensionKind, from: Pt, to: Option<Pt>, at: Pt, layer: Option<LayerId>, height: Option<Nm> }
}

/// Every place an end can stick to, with its name.
fn anchors(b: &Board) -> Vec<(Anchor, String)> {
    let mut out = Vec::new();
    for (id, f) in &b.footprints {
        for p in &f.footprint.pads {
            let name = if p.number.is_empty() {
                format!("hole of {}", f.designator)
            } else {
                format!("{}.{}", f.designator, p.number)
            };
            out.push((Anchor::Part(*id, p.at), name));
        }
        out.push((
            Anchor::Part(*id, Pt::default()),
            format!("origin of {}", f.designator),
        ));
    }
    out.extend(
        b.vias
            .keys()
            .map(|id| (Anchor::Via(*id), "via".to_string())),
    );
    out.extend((0..b.outline.len()).map(|i| (Anchor::Edge(i), "corner of the board".into())));
    out
}
fn spot(b: &Board, a: &Anchor) -> Option<Pt> {
    Some(match a {
        Anchor::Fixed(q) => *q,
        Anchor::Part(id, q) => {
            let f = b.footprints.get(id)?;
            place(*q, f.at, f.rot, f.back)
        }
        Anchor::Via(id) => b.vias.get(id)?.at,
        Anchor::Edge(i) => match &b.outline.get(*i)?.kind {
            DrawingKind::Seg(Seg::Line { a, .. } | Seg::Arc { a, .. }) => *a,
            _ => return None,
        },
        Anchor::Shape(_) => return None,
    })
}
/// The center and radius of a circle, an arc or a round hole.
fn round(b: &Board, kind: DimensionKind, a: &Anchor) -> Option<(Pt, f64)> {
    let drawn = |d: &Drawing| match &d.kind {
        DrawingKind::Circle { c, r } => Some((*c, r.0 as f64)),
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => center(*a, *mid, *b),
        _ => None,
    };
    if kind == DimensionKind::Radius {
        return match a {
            Anchor::Shape(id) => drawn(b.drawings.get(id)?),
            Anchor::Edge(i) => drawn(b.outline.get(*i)?),
            _ => None,
        };
    }
    let r = match a {
        Anchor::Part(id, q) => {
            let mut pads = b.footprints.get(id)?.footprint.pads.iter();
            let d = pads.find_map(|p| p.drill.as_ref().filter(|_| p.at == *q))?;
            d.size.x.min(d.size.y)
        }
        Anchor::Via(id) => b.vias.get(id)?.drill,
        _ => return None,
    };
    Some((spot(b, a)?, r.0 as f64 / 2.0))
}
fn center(a: Pt, m: Pt, z: Pt) -> Option<(Pt, f64)> {
    let f = |q: Pt| ((q.x.0 - a.x.0) as f64, (q.y.0 - a.y.0) as f64);
    let ((mx, my), (zx, zy)) = (f(m), f(z));
    let det = 2.0 * (mx * zy - my * zx);
    if det == 0.0 {
        return None;
    }
    let (m2, z2) = (mx * mx + my * my, zx * zx + zy * zy);
    let (x, y) = ((zy * m2 - my * z2) / det, (mx * z2 - zx * m2) / det);
    Some((a + Pt::new(x.round() as i64, y.round() as i64), x.hypot(y)))
}

type V = (f64, f64);
fn v(p: Pt) -> V {
    (p.x.0 as f64, p.y.0 as f64)
}
fn along(p: V, d: V, k: f64) -> V {
    (p.0 + d.0 * k, p.1 + d.1 * k)
}
fn pt(p: V) -> Pt {
    Pt::new(p.0.round() as i64, p.1.round() as i64)
}
fn unit(d: V) -> Option<V> {
    let l = d.0.hypot(d.1);
    (l > 1.0).then_some((d.0 / l, d.1 / l))
}
/// Two strokes from the tip against the direction `d`.
fn arrow(tip: V, d: V, size: f64) -> [(V, V); 2] {
    let back = along(tip, d, -size);
    let n = (-d.1, d.0);
    [size / 3.0, -size / 3.0].map(|k| (tip, along(back, n, k)))
}
/// What the dimension measures in nm, and its drawings: always the same number for one kind. `None`: there is nothing
/// to measure.
fn draw(b: &Board, d: &Dimension, height: Nm) -> Option<(f64, Vec<DrawingKind>)> {
    let h = height.0 as f64;
    let from = match d.kind {
        DimensionKind::Radius | DimensionKind::Hole => round(b, d.kind, &d.from)?.0,
        _ => spot(b, &d.from)?,
    };
    let (a, at) = (v(from), v(from + d.line));
    let (value, mut lines, mid, flow): (f64, Vec<(V, V)>, V, V);
    let sign;
    if let DimensionKind::Radius | DimensionKind::Hole = d.kind {
        let r = round(b, d.kind, &d.from)?.1;
        let u = unit((at.0 - a.0, at.1 - a.1)).unwrap_or((1.0, 0.0));
        let tip = along(a, u, r);
        // From the figure to the line it is about, on whichever side of it the figure is.
        let out = (at.0 - a.0).hypot(at.1 - a.1) >= r;
        let to = if out { (-u.0, -u.1) } else { u };
        lines = vec![(
            tip,
            if dist(pt(at), pt(tip)) > 1.0 {
                at
            } else {
                along(tip, u, 2.0 * h)
            },
        )];
        lines.extend(arrow(tip, to, h * 0.8));
        (value, sign) = if d.kind == DimensionKind::Hole {
            (2.0 * r, "D")
        } else {
            (r, "R")
        };
        (mid, flow) = (along(at, (0.0, 1.0), -h), (1.0, 0.0));
    } else {
        let z = v(spot(b, d.to.as_ref()?)?);
        let u = match d.kind {
            DimensionKind::Horizontal => (1.0, 0.0),
            DimensionKind::Vertical => (0.0, 1.0),
            _ => unit((z.0 - a.0, z.1 - a.1))?,
        };
        let n = (-u.1, u.0);
        let on = |p: V, d: V| (p.0 - a.0) * d.0 + (p.1 - a.1) * d.1;
        let off = on(at, n);
        let span = on(z, u);
        if span.abs() < 1.0 {
            return None;
        }
        let (p, q) = (along(a, n, off), along(z, n, off - on(z, n)));
        let ext = |from: V, to: V, off: f64| {
            let s = if off < 0.0 { -1.0 } else { 1.0 };
            (
                along(from, n, s * (h * 0.4).min(off.abs())),
                along(to, n, s * h * 0.5),
            )
        };
        let u = if span < 0.0 { (-u.0, -u.1) } else { u };
        let back = (-u.0, -u.1);
        // With no room between them the arrows come from outside.
        let tight = span.abs() < h * 3.0;
        let wide = if tight { h * 2.0 } else { 0.0 };
        lines = vec![
            ext(a, p, off),
            ext(z, q, off - on(z, n)),
            (along(p, back, wide), along(q, u, wide)),
        ];
        let (l, r) = if tight { (u, back) } else { (back, u) };
        lines.extend(arrow(p, l, h * 0.8));
        lines.extend(arrow(q, r, h * 0.8));
        (value, sign) = (span.abs(), "");
        // Beside the line, on the side away from what is measured.
        let side = if off < 0.0 { -h } else { h };
        mid = along(along(p, u, span.abs() / 2.0), n, side);
        flow = u;
    }
    // Read from below or from the right.
    let mut angle = (-flow.1).atan2(flow.0).to_degrees();
    if angle > 90.01 {
        angle -= 180.0;
    } else if angle <= -89.99 {
        angle += 180.0;
    }
    let mut out: Vec<DrawingKind> = (lines.into_iter())
        .map(|(a, b)| DrawingKind::Seg(Seg::Line { a: pt(a), b: pt(b) }))
        .collect();
    out.push(DrawingKind::Text {
        at: pt(mid),
        text: format!("{sign}{:.2} mm", value / 1e6),
        height,
        rot: Angle(((angle * 1000.0).round() as i32).rem_euclid(360_000)),
    });
    Some((value, out))
}
pub fn add(next: &mut Arc<Project>, q: DimensionP) -> Res<Value> {
    use DimensionKind::*;
    let b = board(next)?;
    let height = q.height.unwrap_or(Nm(1_000_000));
    if !(100_000..=50_000_000).contains(&height.0) {
        return Err(bad("height", "The height must be from 0.1 to 50 mm"));
    }
    let single = matches!(q.kind, Radius | Hole);
    match (single, q.to) {
        (true, Some(_)) => {
            return Err(bad("to", "A radius or hole is measured at one place: from"));
        }
        (false, None) => return Err(bad("to", "Give the other end of the distance")),
        _ => {}
    }
    let end = |q: Pt| {
        let all = anchors(b).into_iter();
        let near = all.filter_map(|(a, name)| {
            let d = dist(spot(b, &a)?, q);
            (d <= NEAR).then_some((d, a, name))
        });
        near.min_by(|x, y| x.0.total_cmp(&y.0))
            .map_or((Anchor::Fixed(q), "a fixed place".into()), |x| (x.1, x.2))
    };
    let (from, first) = if single {
        let shapes = (b.drawings.iter())
            .filter(|(id, _)| !b.dimensions.iter().any(|d| d.drawings.contains(id)))
            .map(|(id, _)| (Anchor::Shape(*id), "circle or arc".to_string()));
        let near = anchors(b).into_iter().chain(shapes).filter_map(|(a, n)| {
            let (c, r) = round(b, q.kind, &a)?;
            let d = dist(c, q.from);
            // On the line of an arc, or anywhere in a hole.
            let miss = if q.kind == Hole {
                (d - r).max(0.0)
            } else {
                (d - r).abs().min(d)
            };
            (miss <= 500_000.0).then_some((miss, a, n))
        });
        let found = near.min_by(|x, y| x.0.total_cmp(&y.0));
        let what = if q.kind == Hole {
            "a hole or via"
        } else {
            "a circle or arc, on its line or at its center"
        };
        let (_, a, n) =
            found.ok_or_else(|| bad("from", format!("Nothing to measure there; choose {what}")))?;
        (a, n)
    } else {
        end(q.from)
    };
    let to = q.to.map(end);
    let base = match round(b, q.kind, &from).filter(|_| single) {
        Some((c, _)) => c,
        None => spot(b, &from).unwrap_or(q.from),
    };
    let mut d = Dimension {
        kind: q.kind,
        from,
        to: to.as_ref().map(|t| t.0),
        line: q.at - base,
        drawings: Vec::new(),
    };
    let (value, drawn) = draw(b, &d, height).ok_or_else(|| {
        let way = match q.kind {
            Horizontal => " in x",
            Vertical => " in y",
            _ => "",
        };
        bad("to", format!("The two ends are at the same place{way}"))
    })?;
    let b = board_mut(next)?;
    let layer = match q.layer {
        Some(l) => l,
        None => match b.layers.iter().find(|l| l.kind == LayerKind::User) {
            Some(l) => l.id,
            None if b.layers.iter().any(|l| l.id == DRAWINGS) => {
                return Err(bad("layer", "Choose a layer; the board has no user layer"));
            }
            None => {
                let mut taken = b.layers.iter().map(|l| l.name.clone()).collect();
                b.layers.push(Layer {
                    id: DRAWINGS,
                    name: cc_net::unique_name("Dwgs.User", &mut taken),
                    kind: LayerKind::User,
                    thickness: Nm(0),
                    epsilon_r: None,
                });
                DRAWINGS
            }
        },
    };
    let kind = b.layers.iter().find(|l| l.id == layer).map(|l| l.kind);
    if matches!(
        kind,
        None | Some(LayerKind::Copper | LayerKind::Edge | LayerKind::Dielectric)
    ) {
        return Err(bad(
            "layer",
            "Choose a layer of the board that is not copper, dielectric or the board edge",
        ));
    }
    let text = drawn.iter().find_map(|k| match k {
        DrawingKind::Text { text, .. } => Some(text.clone()),
        _ => None,
    });
    for kind in drawn {
        let id = ShapeId::new();
        d.drawings.push(id);
        b.drawings.insert(id, drawing(kind, layer, height));
    }
    let ids = json!(d.drawings);
    b.dimensions.push(d);
    let mut out = json!({"value": value.round() as i64, "text": text, "from": first, "ids": ids, "layer": layer});
    if let Some((_, name)) = to {
        out["to"] = json!(name);
    }
    Ok(out)
}
fn drawing(kind: DrawingKind, layer: LayerId, height: Nm) -> Drawing {
    let width = match kind {
        DrawingKind::Text { .. } => Nm(height.0 / 8),
        _ => LINE,
    };
    Drawing { layer, width, kind }
}
fn start(k: &DrawingKind) -> Option<Pt> {
    match k {
        DrawingKind::Seg(Seg::Line { a, .. }) => Some(*a),
        DrawingKind::Text { at, .. } => Some(*at),
        _ => None,
    }
}

/// After every command: each dimension measures what is there now, or goes with what it measured.
pub fn redraw(old: &Project, next: &mut Arc<Project>, out: &mut Value) {
    let Some(b) = next.board.as_ref().filter(|b| !b.dimensions.is_empty()) else {
        return;
    };
    let nothing = Board::default();
    let was = old.board.as_ref().unwrap_or(&nothing);
    if std::ptr::eq(b, was) || b == was {
        return;
    }
    let mut now = b.clone();
    let mut gone = 0;
    for mut d in std::mem::take(&mut now.dimensions) {
        let known = was.dimensions.iter().any(|x| x.drawings == d.drawings);
        let there = d.drawings.iter().all(|id| b.drawings.contains_key(id));
        let base = |b: &Board, d: &Dimension| {
            round(b, d.kind, &d.from)
                .filter(|_| d.to.is_none())
                .map(|x| x.0)
                .or_else(|| spot(b, &d.from))
        };
        let before = base(was, &d).filter(|_| known);
        if was.outline.len() != b.outline.len() && known {
            // Other corners: each end goes to the nearest one.
            let radius = d.kind == DimensionKind::Radius;
            for a in std::iter::once(&mut d.from).chain(&mut d.to) {
                let place = |b: &Board, i: usize| {
                    let e = Anchor::Edge(i);
                    if radius {
                        round(b, d.kind, &e).map(|x| x.0)
                    } else {
                        spot(b, &e)
                    }
                };
                if let Anchor::Edge(i) = a
                    && let Some(q) = place(was, *i)
                {
                    let all = (0..b.outline.len()).filter_map(|k| Some((k, place(b, k)?)));
                    let near = all.min_by(|x, y| dist(x.1, q).total_cmp(&dist(y.1, q)));
                    *i = near.map_or(usize::MAX, |x| x.0);
                }
            }
        }
        // Moved by hand, or put on another layer or in another size: that stays.
        let changed = d.drawings.iter().find_map(|id| {
            let (x, y) = (was.drawings.get(id)?, b.drawings.get(id)?);
            (known && x != y).then_some((x, y))
        });
        if let Some((x, y)) = changed
            && let (Some(p), Some(q)) = (start(&x.kind), start(&y.kind))
        {
            let base = before
                .zip(base(b, &d))
                .map_or(Pt::default(), |(p, q)| q - p);
            d.line = d.line + (q - p) - base;
        }
        let first = d.drawings.iter().find_map(|id| b.drawings.get(id));
        let layer = changed.map(|x| x.1).or(first).map_or(DRAWINGS, |x| x.layer);
        let height = d.drawings.iter().find_map(|id| {
            let k = &b.drawings.get(id)?.kind;
            match k {
                DrawingKind::Text { height, .. } => Some(*height),
                _ => None,
            }
        });
        let height = height.unwrap_or(Nm(1_000_000));
        let drawn = draw(b, &d, height).filter(|x| there && x.1.len() == d.drawings.len());
        let Some((_, drawn)) = drawn else {
            now.drawings.retain(|id, _| !d.drawings.contains(id));
            gone += 1;
            continue;
        };
        for (id, kind) in d.drawings.iter().zip(drawn) {
            now.drawings.insert(*id, drawing(kind, layer, height));
        }
        now.dimensions.push(d);
    }
    if now != *b {
        Arc::make_mut(next).board = Some(now);
        if gone > 0
            && let Some(o) = out.as_object_mut()
        {
            o.insert("dimensions_removed".into(), json!(gone));
        }
    }
}
