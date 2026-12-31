//! Copper pour.
use cc_drc::{Drc, TEARDROP, THERMAL_GAP, art, bare_hole, drilled};
use cc_geom::{dist, in_ring, ops, place, segments_touch};
use cc_model::*;
use std::f64::consts::{PI, TAU};

const EDGE_GAP: Nm = Nm(500_000);
const SPOKE_WIDTH: i64 = 400_000;
/// Keeps the clearance from dropping when a round corner is split into chords.
const SLACK: Nm = Nm(5_000);
/// Largest deviation of a chord from the arc (nm).
const CHORD_ERR: f64 = 2_000.0;

/// Fill of the zone on this layer. Empty if the zone does not exist, is not on the layer or is a keepout.
/// A teardrop is filled as drawn, or not at all once its track has moved or other copper came too close.
pub fn fill(p: &Project, zone: ZoneId, layer: LayerId) -> Vec<Poly> {
    let Some(board) = &p.board else {
        return Vec::new();
    };
    let Some(z) = board.zones.get(&zone) else {
        return Vec::new();
    };
    if z.keepout || z.outline.len() < 3 || !z.layers.contains(&layer) {
        return Vec::new();
    }
    // shortcut: every teardrop sets up its own rule check; share one if boards with thousands of them fill slowly.
    let drc = Drc::new(p);
    if z.priority >= TEARDROP {
        let fits = drc.teardrop_fits(z);
        return fits.then(|| poly(z.outline.clone())).into_iter().collect();
    }
    // Copper of another net with its clearance around it. `grow` draws the copper grown by a distance.
    let clear = |net: Option<&NetName>, least: Nm, grow: &dyn Fn(Nm) -> Vec<Poly>| {
        let (out, areas) = drc.needs(z.net.as_ref(), net);
        let mut cut = Vec::new();
        let mut rest = Vec::new();
        for (ring, need) in areas {
            let (area, need) = (poly(ring.to_vec()), need.max(least));
            let near = grow(need);
            if !boxes_meet(&near, &area.outer) {
                continue;
            }
            // The value holds if either end of the gap is inside the area. SLACK keeps the fill off its border.
            let inside = ops::offset(std::slice::from_ref(&area), SLACK);
            cut.extend(intersection(&near, &inside));
            cut.extend(ops::offset(
                &intersection(&grow(Nm(0)), &inside),
                grown(need),
            ));
            rest.push(area);
        }
        let near = grow(out.max(least));
        if rest.is_empty() {
            return near;
        }
        let inside = ops::offset(&rest, Nm(-SLACK.0));
        cut.extend(ops::difference(&near, &inside));
        cut.extend(ops::offset(
            &ops::difference(&grow(Nm(0)), &inside),
            grown(out.max(least)),
        ));
        cut
    };
    let same = |net: Option<&NetName>| net.is_some() && net == z.net.as_ref();
    let mut cut: Vec<Poly> = Vec::new();
    // Centre lines of same-net copper on this layer: island removal checks them.
    let mut anchors: Vec<(Pt, Pt)> = Vec::new();

    for t in board.tracks.values().filter(|t| t.layer == layer) {
        let path = flatten(&t.seg);
        for w in path.windows(2) {
            if same(t.net.as_ref()) {
                anchors.push((w[0], w[1]));
            } else {
                cut.extend(clear(t.net.as_ref(), Nm(0), &|gap| {
                    vec![capsule(w[0], w[1], Nm(t.width.0 / 2) + gap)]
                }));
            }
        }
    }
    for v in board.vias.values() {
        if !(v.from.min(v.to)..=v.from.max(v.to)).contains(&layer) {
            continue;
        }
        if same(v.net.as_ref()) {
            anchors.push((v.at, v.at));
        } else {
            cut.extend(clear(v.net.as_ref(), Nm(0), &|gap| {
                vec![capsule(v.at, v.at, Nm(v.size.0 / 2) + gap)]
            }));
        }
    }
    for f in board.footprints.values() {
        for pad in f.footprint.pads.iter().filter(|q| on_layer(q, f, layer)) {
            let world = |ring: Vec<Pt>| Poly {
                outer: ring
                    .into_iter()
                    .map(|q| place(place(q, pad.at, pad.rot, false), f.at, f.rot, f.back))
                    .collect(),
                holes: Vec::new(),
            };
            let at = place(pad.at, f.at, f.rot, f.back);
            let (shape, net) = match &pad.drill {
                // Nothing connects to a bare hole.
                Some(d) if bare_hole(pad) => (world(pad_ring(&drilled(pad, d))), None),
                _ => (world(pad_ring(pad)), f.nets.get(&pad.number)),
            };
            if same(net) {
                anchors.push((at, at));
                let ring = ops::offset(std::slice::from_ref(&shape), THERMAL_GAP);
                let half = SPOKE_WIDTH.min(pad.size.x.0).min(pad.size.y.0) / 2;
                let reach = THERMAL_GAP.0 + SLACK.0 + 100_000;
                let keep = [
                    shape,
                    world(rect(pad.size.x.0 / 2 + reach, half)),
                    world(rect(half, pad.size.y.0 / 2 + reach)),
                ];
                cut.extend(ops::difference(&ring, &keep));
            } else {
                let shape = [shape];
                cut.extend(clear(net, Nm(0), &|gap| ops::offset(&shape, grown(gap))));
            }
        }
    }
    for (id, o) in &board.zones {
        // At equal priority the smaller id wins; otherwise two nets would be poured on top of each other.
        let wins = o.priority > z.priority || (o.priority == z.priority && *id < zone);
        if *id == zone || !o.layers.contains(&layer) || o.outline.len() < 3 || !(o.keepout || wins)
        {
            continue;
        }
        // A teardrop joins the pour of its own net; one that lost its track is no copper.
        if o.priority >= TEARDROP && (same(o.net.as_ref()) || !drc.teardrop_fits(o)) {
            continue;
        }
        let area = poly(o.outline.clone());
        if o.keepout || same(o.net.as_ref()) {
            cut.push(area);
        } else {
            let area = [area];
            cut.extend(clear(o.net.as_ref(), Nm(0), &|gap| {
                ops::offset(&area, grown(gap))
            }));
        }
    }
    for a in art(board).into_iter().filter(|a| a.layer == layer) {
        let net = a.net.as_ref();
        if same(net) {
            anchors.extend(a.pts.windows(2).map(|w| (w[0], w[1])));
            continue;
        }
        let r = Nm(a.r.ceil() as i64);
        if a.closed {
            let shape = [poly(a.pts)];
            cut.extend(clear(net, Nm(0), &|gap| {
                ops::offset(&shape, grown(gap + r))
            }));
            continue;
        }
        let lines = a.pts.windows(2).map(|w| (w[0], w[1]));
        let dot = (a.pts.len() == 1).then(|| (a.pts[0], a.pts[0]));
        for (from, to) in lines.chain(dot) {
            cut.extend(clear(net, Nm(0), &|gap| vec![capsule(from, to, r + gap)]));
        }
    }
    let edges: Vec<(Pt, Pt)> = board_edge(board)
        .iter()
        .flat_map(|d| edges_of(&d.kind))
        .collect();
    for &(a, b) in &edges {
        cut.extend(clear(None, EDGE_GAP, &|gap| vec![capsule(a, b, gap)]));
    }

    // Edge lines of a footprint may be open, so they cut but do not say what is inside.
    let drawn = board.outline.iter().chain(board.drawings.values());
    let own: Vec<(Pt, Pt)> = drawn
        .filter(|d| d.layer == EDGE)
        .flat_map(|d| edges_of(&d.kind))
        .collect();
    let mut out = ops::difference(&[poly(z.outline.clone())], &cut);
    // The edge strip is cut out, so each piece is either fully inside or fully outside the board.
    out.retain(|q| {
        (own.is_empty() || q.outer.first().is_some_and(|&v| inside(v, &own)))
            && anchors.iter().any(|&(a, b)| touches(q, a, b))
    });
    out
}

fn poly(outer: Vec<Pt>) -> Poly {
    Poly {
        outer,
        holes: Vec::new(),
    }
}
fn intersection(a: &[Poly], b: &[Poly]) -> Vec<Poly> {
    ops::difference(a, &ops::difference(a, b))
}
fn boxes_meet(a: &[Poly], b: &[Pt]) -> bool {
    let span = |v: &mut dyn Iterator<Item = Nm>| {
        v.fold((Nm(i64::MAX), Nm(i64::MIN)), |(l, h), x| {
            (l.min(x), h.max(x))
        })
    };
    let pts = || a.iter().flat_map(|p| &p.outer);
    let apart = |(a, b): (Nm, Nm), (c, d): (Nm, Nm)| a > d || c > b;
    !apart(
        span(&mut pts().map(|p| p.x)),
        span(&mut b.iter().map(|p| p.x)),
    ) && !apart(
        span(&mut pts().map(|p| p.y)),
        span(&mut b.iter().map(|p| p.y)),
    )
}

/// `ops::offset` draws corners with chords of 1/64 turn and loses 1 - cos(pi/64) = 0.1205% of the margin; 1/800 covers it.
fn grown(gap: Nm) -> Nm {
    gap + SLACK + Nm(gap.0 / 800)
}

/// A pad with a hole cuts every copper layer; for a footprint on the back the layers swap.
fn on_layer(pad: &Pad, f: &Placed, layer: LayerId) -> bool {
    let local = match layer {
        F_CU if f.back => B_CU,
        B_CU if f.back => F_CU,
        l => l,
    };
    pad.drill.is_some() || pad.layers.contains(&local)
}

fn rect(hx: i64, hy: i64) -> Vec<Pt> {
    vec![
        Pt::new(-hx, -hy),
        Pt::new(hx, -hy),
        Pt::new(hx, hy),
        Pt::new(-hx, hy),
    ]
}

/// Unrotated outline, relative to the pad centre.
fn pad_ring(pad: &Pad) -> Vec<Pt> {
    let (hx, hy) = (pad.size.x.0 / 2, pad.size.y.0 / 2);
    let r = match &pad.shape {
        PadShape::Polygon(v) if v.len() >= 3 => return v.clone(),
        PadShape::Rect | PadShape::Polygon(_) => 0,
        PadShape::Round | PadShape::Oval => hx.min(hy),
        PadShape::RoundRect { radius } => radius.0.clamp(0, hx.min(hy)),
    };
    if r == 0 {
        return rect(hx, hy);
    }
    let (cx, cy) = (hx - r, hy - r);
    [(cx, cy), (-cx, cy), (-cx, -cy), (cx, -cy)]
        .iter()
        .enumerate()
        .flat_map(|(i, &(x, y))| arc(Pt::new(x, y), r as f64, i as f64 * PI / 2.0, PI / 2.0))
        .collect()
}

fn arc(c: Pt, r: f64, from: f64, sweep: f64) -> Vec<Pt> {
    let step = 2.0 * (1.0 - CHORD_ERR / r.max(CHORD_ERR * 4.0)).acos();
    let n = ((sweep.abs() / step).ceil() as usize).max(1);
    (0..=n)
        .map(|i| {
            let (s, k) = (from + sweep * i as f64 / n as f64).sin_cos();
            c + Pt::new((r * k).round() as i64, (r * s).round() as i64)
        })
        .collect()
}

/// Polygon that fully covers distance r from the a-b axis; a circle if a == b.
fn capsule(a: Pt, b: Pt, r: Nm) -> Poly {
    let r = (r + SLACK).0 as f64;
    let dir = ((b.y.0 - a.y.0) as f64).atan2((b.x.0 - a.x.0) as f64);
    let mut outer = arc(b, r, dir - PI / 2.0, PI);
    outer.extend(arc(a, r, dir + PI / 2.0, PI));
    Poly {
        outer,
        holes: Vec::new(),
    }
}

fn flatten(s: &Seg) -> Vec<Pt> {
    let (a, m, b) = match *s {
        Seg::Line { a, b } => return vec![a, b],
        Seg::Arc { a, mid, b } => (a, mid, b),
    };
    let rel = |p: Pt| ((p.x.0 - a.x.0) as f64, (p.y.0 - a.y.0) as f64);
    let ((mx, my), (bx, by)) = (rel(m), rel(b));
    let d = 2.0 * (mx * by - my * bx);
    if d == 0.0 {
        return vec![a, m, b];
    }
    let (m2, b2) = (mx * mx + my * my, bx * bx + by * by);
    let (cx, cy) = ((by * m2 - my * b2) / d, (mx * b2 - bx * m2) / d);
    let c = a + Pt::new(cx.round() as i64, cy.round() as i64);
    let from = (-cy).atan2(-cx);
    let ccw = ((by - cy).atan2(bx - cx) - from).rem_euclid(TAU);
    let mut v = arc(c, dist(a, c), from, if d > 0.0 { ccw } else { ccw - TAU });
    // Rounding must not move the ends: they have to stay shared with the neighbouring segment.
    v[0] = a;
    if let Some(l) = v.last_mut() {
        *l = b;
    }
    v
}

fn ring_edges(r: &[Pt]) -> Vec<(Pt, Pt)> {
    (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])).collect()
}

fn edges_of(k: &DrawingKind) -> Vec<(Pt, Pt)> {
    match k {
        DrawingKind::Seg(s) => flatten(s).windows(2).map(|w| (w[0], w[1])).collect(),
        DrawingKind::Circle { c, r } => ring_edges(&arc(*c, r.0 as f64, 0.0, TAU)[1..]),
        DrawingKind::Poly(q) => std::iter::once(&q.outer)
            .chain(&q.holes)
            .flat_map(|r| ring_edges(r))
            .collect(),
        DrawingKind::Text { .. } => Vec::new(),
    }
}

/// Even-odd rule; the order of the edges does not matter. p must not lie on an edge.
fn inside(p: Pt, edges: &[(Pt, Pt)]) -> bool {
    edges
        .iter()
        .filter(|(a, b)| {
            (a.y > p.y) != (b.y > p.y) && ((cc_geom::cross(*a, *b, p) > 0) == (b.y > a.y))
        })
        .count()
        % 2
        == 1
}

fn touches(q: &Poly, a: Pt, b: Pt) -> bool {
    (in_ring(a, &q.outer) && !q.holes.iter().any(|h| in_ring(a, h)))
        || std::iter::once(&q.outer)
            .chain(&q.holes)
            .flat_map(|r| ring_edges(r))
            .any(|(c, d)| segments_touch(a, b, c, d))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn net(s: &str) -> Option<NetName> {
        Some(NetName(s.into()))
    }
    fn covered(f: &[Poly], x: f64, y: f64) -> bool {
        let p = Pt::mm(x, y);
        f.iter()
            .any(|q| in_ring(p, &q.outer) && !q.holes.iter().any(|h| in_ring(p, h)))
    }
    fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Pt> {
        vec![
            Pt::mm(x0, y0),
            Pt::mm(x1, y0),
            Pt::mm(x1, y1),
            Pt::mm(x0, y1),
        ]
    }
    fn zone(name: &str, outline: Vec<Pt>, priority: u32, keepout: bool) -> Zone {
        Zone {
            net: net(name),
            layers: vec![F_CU],
            outline,
            priority,
            keepout,
            fill: Default::default(),
            filled_at: None,
        }
    }
    fn placed(name: &str, x: f64, y: f64) -> Placed {
        Placed {
            symbol: None,
            designator: name.into(),
            footprint: Footprint {
                pads: vec![Pad {
                    margin: Default::default(),
                    number: "1".into(),
                    at: Pt::default(),
                    rot: Angle(0),
                    size: Pt::mm(2.0, 2.0),
                    shape: PadShape::Rect,
                    drill: None,
                    layers: vec![F_CU],
                }],
                ..Default::default()
            },
            at: Pt::mm(x, y),
            rot: Angle(0),
            back: false,
            locked: false,
            nets: BTreeMap::from([("1".into(), NetName(name.into()))]),
            not_fitted: false,
            value: String::new(),
        }
    }
    /// 30x20 mm board; the zone extends past it. GND pad at (5,10), VCC pad at (15,10).
    fn project() -> Project {
        let outline = Poly {
            outer: square(0.0, 0.0, 30.0, 20.0),
            holes: vec![],
        };
        let b = Board {
            outline: vec![Drawing {
                layer: EDGE,
                width: Nm(0),
                kind: DrawingKind::Poly(outline),
            }],
            footprints: BTreeMap::from([
                (FootprintId(1), placed("0", 5.0, 10.0)),
                (FootprintId(2), placed("VCC", 15.0, 10.0)),
            ]),
            zones: BTreeMap::from([(
                ZoneId(1),
                zone("0", square(-5.0, -5.0, 35.0, 25.0), 0, false),
            )]),
            ..Default::default()
        };
        Project {
            board: Some(b),
            ..Default::default()
        }
    }

    #[test]
    fn clearance_thermal_and_edge() {
        let f = fill(&project(), ZoneId(1), F_CU);
        assert!(covered(&f, 10.0, 10.0));
        // The foreign pad and its clearance are empty, beyond them it is filled.
        assert!(!covered(&f, 15.0, 10.0) && !covered(&f, 16.19, 10.0));
        assert!(covered(&f, 16.3, 10.0));
        // Thermal: the four spokes are filled, the diagonals between them are empty.
        for (x, y) in [(6.12, 10.0), (3.88, 10.0), (5.0, 11.12), (5.0, 8.88)] {
            assert!(covered(&f, x, y), "{x} {y}");
        }
        assert!(!covered(&f, 6.12, 10.6) && !covered(&f, 4.4, 8.88));
        // Edge margin and outside the board.
        assert!(!covered(&f, 0.4, 5.0) && covered(&f, 0.6, 5.0) && !covered(&f, -2.0, 5.0));
        assert!(fill(&project(), ZoneId(1), B_CU).is_empty());
    }

    #[test]
    fn island_is_removed() {
        let mut p = project();
        let b = p.board.as_mut().unwrap();
        let t = Track {
            net: net("VCC"),
            layer: F_CU,
            width: Nm::mm(0.3),
            seg: Seg::Line {
                a: Pt::mm(20.0, -1.0),
                b: Pt::mm(20.0, 21.0),
            },
            locked: false,
        };
        b.tracks.insert(TrackId(1), t);
        let f = fill(&p, ZoneId(1), F_CU);
        assert!(covered(&f, 10.0, 5.0) && !covered(&f, 25.0, 10.0));
        // The island comes back once a via of the same net is placed on it.
        let v = Via {
            net: net("0"),
            at: Pt::mm(25.0, 10.0),
            size: Nm::mm(0.8),
            drill: Nm::mm(0.4),
            from: F_CU,
            to: B_CU,
            locked: false,
            finish: Default::default(),
        };
        p.board.as_mut().unwrap().vias.insert(ViaId(1), v);
        assert!(covered(&fill(&p, ZoneId(1), F_CU), 25.0, 10.0));
    }

    #[test]
    fn keepout_and_priority() {
        let mut p = project();
        let z = &mut p.board.as_mut().unwrap().zones;
        z.insert(ZoneId(2), zone("", square(8.0, 2.0, 11.0, 5.0), 0, true));
        z.insert(
            ZoneId(3),
            zone("VCC", square(12.0, 7.0, 18.0, 13.0), 1, false),
        );
        let f = fill(&p, ZoneId(1), F_CU);
        assert!(!covered(&f, 9.0, 3.0) && covered(&f, 9.0, 6.0));
        assert!(!covered(&f, 11.9, 10.0) && covered(&f, 11.7, 10.0));
        assert!(covered(&fill(&p, ZoneId(3), F_CU), 12.5, 10.0));
        assert!(fill(&p, ZoneId(2), F_CU).is_empty());
    }

    /// A pour must keep off drawings on its layer, and DRC must agree.
    #[test]
    fn copper_drawings_are_cut_out() {
        let mut p = project();
        let kinds = [
            DrawingKind::Seg(Seg::Line {
                a: Pt::mm(8.0, 4.0),
                b: Pt::mm(12.0, 4.0),
            }),
            DrawingKind::Circle {
                c: Pt::mm(22.0, 5.0),
                r: Nm::mm(1.0),
            },
            DrawingKind::Poly(poly(square(20.0, 12.0, 24.0, 15.0))),
        ];
        let b = p.board.as_mut().unwrap();
        for (i, kind) in kinds.into_iter().enumerate() {
            let width = Nm::mm(0.2);
            let d = Drawing {
                layer: F_CU,
                width,
                kind,
            };
            b.drawings.insert(ShapeId(i as u128), d);
        }
        let f = fill(&p, ZoneId(1), F_CU);
        assert!(!covered(&f, 10.0, 4.29) && covered(&f, 10.0, 4.32));
        assert!(!covered(&f, 23.29, 5.0) && covered(&f, 23.32, 5.0));
        assert!(!covered(&f, 24.29, 13.0) && covered(&f, 24.32, 13.0));
        // The bar of a "T" lies 1 mm above the centre and is 2/3 of the height wide; the pen is 0.3 mm.
        let kind = DrawingKind::Text {
            at: Pt::mm(10.0, 16.0),
            text: "T".into(),
            height: Nm::mm(2.0),
            rot: Angle(0),
        };
        let b = p.board.as_mut().unwrap();
        let d = Drawing {
            layer: F_CU,
            width: Nm(0),
            kind,
        };
        b.drawings.insert(ShapeId(9), d);
        let f = fill(&p, ZoneId(1), F_CU);
        assert!(!covered(&f, 10.0, 14.67) && covered(&f, 10.0, 14.63));
        assert!(!covered(&f, 10.34, 16.5) && covered(&f, 10.37, 16.5));
        let (mut p, bad) = filled(p);
        let errors = bad.iter().filter(|f| f.severity == Severity::Error);
        assert_eq!(errors.count(), 0, "{bad:#?}");
        // The check sees them: copper of the stale fill under a new drawing is a short.
        let b = p.board.as_mut().unwrap();
        b.drawings.get_mut(&ShapeId(0)).unwrap().kind = DrawingKind::Circle {
            c: Pt::mm(10.0, 16.0),
            r: Nm::mm(1.0),
        };
        let bad = Drc::new(&p).check(&Default::default());
        let hit =
            |f: &Finding| f.code == "short" && f.subjects.contains(&Item::BoardShape(ShapeId(0)));
        assert!(bad.iter().any(hit), "{bad:#?}");
    }

    #[test]
    fn teardrops_fill_until_their_track_moves() {
        let mut p = project();
        let track = |net_: &str, x0, y0, x1, y1| Track {
            net: net(net_),
            layer: F_CU,
            width: Nm::mm(0.25),
            seg: Seg::Line {
                a: Pt::mm(x0, y0),
                b: Pt::mm(x1, y1),
            },
            locked: false,
        };
        let b = p.board.as_mut().unwrap();
        b.tracks
            .insert(TrackId(1), track("VCC", 15.0, 10.0, 22.0, 10.0));
        b.tracks
            .insert(TrackId(2), track("0", 5.0, 10.0, 8.0, 13.0));
        let drops = Drc::new(&p).teardrops(&|_| true);
        assert_eq!(drops.len(), 2);
        let b = p.board.as_mut().unwrap();
        for (i, z) in drops.into_iter().enumerate() {
            b.zones.insert(ZoneId(10 + i as u128), z);
        }
        let (mut p, bad) = filled(p);
        assert!(bad.is_empty(), "{bad:#?}");
        let b = p.board.as_ref().unwrap();
        // Copper beside the 0.25 mm track, and the pour keeps off it.
        assert!(covered(&b.zones[&ZoneId(10)].fill[&F_CU], 16.3, 10.3));
        assert!(!covered(&b.zones[&ZoneId(1)].fill[&F_CU], 16.3, 10.5));
        // Copper that comes too close, then a moved track.
        let near = track("X", 16.2, 11.3, 19.0, 11.3);
        let mut q = p.clone();
        let b = q.board.as_mut().unwrap();
        b.tracks.insert(TrackId(3), near);
        let with_drop = fill(&q, ZoneId(10), F_CU);
        assert!(!with_drop.is_empty(), "0.3 mm away is allowed");
        b_shift(&mut q, TrackId(3), Pt::mm(0.0, -0.65));
        assert!(fill(&q, ZoneId(10), F_CU).is_empty());
        b_shift(&mut p, TrackId(1), Pt::mm(0.0, 0.1));
        assert!(fill(&p, ZoneId(10), F_CU).is_empty());
        assert!(!fill(&p, ZoneId(11), F_CU).is_empty());
    }
    fn b_shift(p: &mut Project, id: TrackId, by: Pt) {
        let t = p.board.as_mut().unwrap().tracks.get_mut(&id).unwrap();
        if let Seg::Line { a, b } = &mut t.seg {
            (*a, *b) = (*a + by, *b + by);
        }
    }

    #[test]
    fn shapes() {
        let c = capsule(Pt::mm(1.0, 1.0), Pt::mm(4.0, 5.0), Nm::mm(0.5));
        for (a, b) in ring_edges(&c.outer) {
            let m = Pt::new((a.x.0 + b.x.0) / 2, (a.y.0 + b.y.0) / 2);
            assert!(cc_geom::dist_pt_seg(m, Pt::mm(1.0, 1.0), Pt::mm(4.0, 5.0)) >= 499_999.0);
        }
        for (mid, want) in [(1.0, 1.0), (-1.0, -1.0)] {
            let v = flatten(&Seg::Arc {
                a: Pt::mm(-1.0, 0.0),
                mid: Pt::mm(0.0, mid),
                b: Pt::mm(1.0, 0.0),
            });
            assert!(v.iter().any(|q| dist(*q, Pt::mm(0.0, want)) < 100_000.0));
            assert!(v.iter().all(|q| q.y.0 as f64 * want >= -2.0));
            for w in v.windows(2) {
                let d = cc_geom::dist_pt_seg(Pt::default(), w[0], w[1]);
                assert!((997_990.0..=1_000_002.0).contains(&d));
            }
        }
    }

    /// Fills every zone with the real pour and checks the whole board.
    fn filled(mut p: Project) -> (Project, Vec<Finding>) {
        let zones = p.board.as_ref().unwrap().zones.clone();
        for (id, z) in zones {
            let f: BTreeMap<_, _> = z.layers.iter().map(|&l| (l, fill(&p, id, l))).collect();
            assert!(f.values().all(|v| !v.is_empty()), "{id:?} is empty");
            let z = p.board.as_mut().unwrap().zones.get_mut(&id).unwrap();
            (z.fill, z.filled_at) = (f, Some(1));
        }
        let bad = Drc::new(&p).check(&Default::default());
        (p, bad)
    }
    /// Ground on both sides; rotated pads, pads on the back, an arc track, a via.
    fn busy(clearance: Option<Nm>) -> Project {
        let mut p = samples::divider();
        if let Some(c) = clearance {
            let r = Rule {
                name: String::new(),
                scope: Scope::Pair(NetName("0".into()), NetName("X".into())),
                limits: Limits {
                    clearance: Some(c),
                    ..Default::default()
                },
            };
            p.rules.insert(RuleId(1), r);
        }
        let b = p.board.as_mut().unwrap();
        for (id, l) in [(1, F_CU), (2, B_CU)] {
            let mut z = zone("0", square(-1.0, -1.0, 41.0, 31.0), 0, false);
            z.layers = vec![l];
            b.zones.insert(ZoneId(id), z);
        }
        let shapes = [
            PadShape::Rect,
            PadShape::Round,
            PadShape::Oval,
            PadShape::RoundRect {
                radius: Nm(300_000),
            },
        ];
        for (i, shape) in shapes.into_iter().enumerate() {
            for back in [false, true] {
                let mut f = placed("X", 5.0 + 10.0 * i as f64, 24.0);
                let q = &mut f.footprint.pads[0];
                (q.shape, q.rot, q.at) = (shape.clone(), Angle(17_000), Pt::mm(0.4, 0.3));
                q.size = Pt::mm(2.0, 1.2);
                (f.rot, f.back) = (Angle(33_000), back);
                let id = FootprintId(100 + 2 * i as u128 + u128::from(back));
                b.footprints.insert(id, f);
            }
        }
        let arc = |net_: &str, layer| Track {
            net: net(net_),
            layer,
            width: Nm::mm(0.25),
            seg: Seg::Arc {
                a: Pt::mm(4.0, 5.0),
                mid: Pt::mm(20.0, 3.0),
                b: Pt::mm(36.0, 5.0),
            },
            locked: false,
        };
        b.tracks.insert(TrackId(1), arc("in", B_CU));
        b.vias.insert(
            ViaId(1),
            Via {
                net: net("X"),
                at: Pt::mm(20.0, 20.0),
                size: Nm::mm(0.8),
                drill: Nm::mm(0.4),
                from: F_CU,
                to: B_CU,
                locked: false,
                finish: Default::default(),
            },
        );
        p
    }

    /// Without a ground via, the bottom pour of the sample hangs on one pad; that is the only finding.
    fn only_starved(bad: &[Finding]) {
        assert_eq!(bad.len(), 1, "{bad:#?}");
        assert_eq!(
            (bad[0].code.as_str(), bad[0].severity),
            ("starved-thermal", Severity::Warning)
        );
        let want = [Item::Pad(FootprintId(1), "2".into()), Item::Zone(ZoneId(2))];
        assert_eq!(bad[0].subjects, want);
    }
    fn ground_via() -> Via {
        Via {
            net: net("0"),
            at: Pt::mm(12.0, 20.0),
            size: Nm::mm(0.8),
            drill: Nm::mm(0.4),
            from: F_CU,
            to: B_CU,
            locked: false,
            finish: Default::default(),
        }
    }

    #[test]
    fn real_pour_passes_drc() {
        let mut p = busy(None);
        let vias = |p: &mut Project| {
            p.board
                .as_mut()
                .unwrap()
                .vias
                .insert(ViaId(9), ground_via())
        };
        vias(&mut p);
        let (_, bad) = filled(p);
        assert!(bad.is_empty(), "{bad:#?}");
        let (mut p, bad) = filled(busy(None));
        only_starved(&bad);
        // The check really works: a track added while the fill is stale is caught.
        let b = p.board.as_mut().unwrap();
        let mut t = b.tracks[&TrackId(1)].clone();
        t.layer = F_CU;
        t.net = net("X");
        b.tracks.insert(TrackId(2), t);
        let bad = Drc::new(&p).check(&Default::default());
        assert!(
            bad.iter()
                .any(|f| f.code == "short" && f.subjects.contains(&Item::Zone(ZoneId(1))))
        );
    }

    /// The chord error grows with the clearance; its 0.12% exceeds the fixed 5 µm margin only above ~4.2 mm.
    #[test]
    fn large_pair_clearance_survives_chords() {
        let (_, bad) = filled(busy(Some(Nm::mm(6.0))));
        let bad: Vec<_> = bad
            .iter()
            .filter(|f| f.code != "starved-thermal")
            .filter(|f| f.subjects.iter().any(|s| matches!(s, Item::Zone(_))))
            .collect();
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn two_nets_and_cutout_pass_drc() {
        let mut p = busy(None);
        let b = p.board.as_mut().unwrap();
        b.zones.insert(
            ZoneId(3),
            zone("X", square(2.0, 21.0, 38.0, 27.0), 1, false),
        );
        b.drawings.insert(
            ShapeId(1),
            Drawing {
                layer: EDGE,
                width: Nm(0),
                kind: DrawingKind::Circle {
                    c: Pt::mm(20.0, 15.0),
                    r: Nm::mm(1.5),
                },
            },
        );
        let (p, bad) = filled(p);
        only_starved(&bad);
        let z = &p.board.as_ref().unwrap().zones[&ZoneId(1)];
        assert!(!covered(&z.fill[&F_CU], 20.0, 15.0));
    }

    fn area_rule(p: &mut Project, ring: Vec<Pt>, c: f64) {
        let id = RuleId(p.rules.len() as u128 + 1);
        let r = Rule {
            name: String::new(),
            scope: Scope::Area(ring),
            limits: Limits {
                clearance: Some(Nm::mm(c)),
                ..Default::default()
            },
        };
        p.rules.insert(id, r);
    }

    #[test]
    fn area_clearance_holds_along_the_whole_edge() {
        let mut p = project();
        // A long VCC track; the areas touch neither its ends nor a corner of the pad at (15,10).
        let t = Track {
            net: net("VCC"),
            layer: F_CU,
            width: Nm::mm(0.2),
            seg: Seg::Line {
                a: Pt::mm(3.0, 4.0),
                b: Pt::mm(27.0, 4.0),
            },
            locked: false,
        };
        let b = p.board.as_mut().unwrap();
        b.tracks.insert(TrackId(1), t);
        let at = Pt::mm(12.0, 15.0);
        b.vias.insert(ViaId(9), Via { at, ..ground_via() });
        area_rule(&mut p, square(9.0, 3.0, 11.0, 5.5), 1.0);
        area_rule(&mut p, square(15.8, 9.8, 17.5, 10.2), 0.8);
        area_rule(&mut p, square(20.0, 3.0, 22.0, 5.0), 0.1);
        let f = fill(&p, ZoneId(1), F_CU);
        // Track: 0.1 + 1.0 inside the first area, 0.1 + 0.2 elsewhere, 0.1 + 0.1 in the loose area.
        assert!(!covered(&f, 10.0, 5.09) && covered(&f, 10.0, 5.12));
        assert!(!covered(&f, 6.0, 4.29) && covered(&f, 6.0, 4.32));
        assert!(!covered(&f, 21.0, 4.19) && covered(&f, 21.0, 4.22));
        // Pad edge at x = 16.
        assert!(!covered(&f, 16.79, 10.0) && covered(&f, 16.82, 10.0));
        assert!(!covered(&f, 14.0 - 0.19, 10.0) && covered(&f, 14.0 - 0.22, 10.0));
        let (_, bad) = filled(p);
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// Strict, loose, overlapping and slanted areas over the busy board: the pour never breaks a rule that DRC checks.
    #[test]
    fn pour_and_drc_agree_on_areas() {
        let mut p = busy(None);
        let slanted = |x: f64, y: f64| {
            [(0.0, -3.1), (4.3, 0.7), (1.2, 5.9), (-3.7, 1.3)]
                .map(|(dx, dy)| Pt::mm(x + dx, y + dy))
                .to_vec()
        };
        for (x, y, c) in [
            (6.0, 23.0, 0.7),
            (15.0, 23.0, 0.1),
            (17.0, 24.0, 0.45),
            (20.0, 5.0, 0.9),
            (30.0, 5.0, 0.12),
            (8.0, 15.0, 0.6),
            (0.0, 10.0, 1.1),
        ] {
            area_rule(&mut p, slanted(x, y), c);
        }
        let b = p.board.as_mut().unwrap();
        b.vias.insert(ViaId(9), ground_via());
        let x = zone("X", square(2.0, 21.0, 38.0, 27.0), 1, false);
        b.zones.insert(ZoneId(3), x);
        let (_, bad) = filled(p);
        let pours: Vec<_> = bad
            .iter()
            .filter(|f| f.subjects.iter().any(|s| matches!(s, Item::Zone(_))))
            .collect();
        assert!(pours.is_empty(), "{pours:#?}");
    }
    #[test]
    fn a_bare_hole_gets_no_spokes() {
        let mut p = project();
        let b = p.board.as_mut().unwrap();
        let pad = &mut b
            .footprints
            .get_mut(&FootprintId(1))
            .unwrap()
            .footprint
            .pads[0];
        pad.shape = PadShape::Round;
        pad.drill = Some(Drill {
            size: Pt::mm(2.0, 2.0),
            plated: false,
        });
        // Something else has to hold the area.
        let mut other = placed("0", 25.0, 10.0);
        other.designator = "other".into();
        b.footprints.insert(FootprintId(3), other);
        let f = fill(&p, ZoneId(1), F_CU);
        assert!(!covered(&f, 6.12, 10.0) && !covered(&f, 5.0, 11.12));
        assert!(covered(&f, 6.3, 10.0));
    }
}
