//! Copper that is drawn: text, lines and filled shapes, on the board and in footprints.
//!
//! The geometry is that of the Gerber files. `cc-fab` gives the letters; how a footprint moves its text and layers
//! is repeated here, and a test compares the two.
use super::*;

/// A line, or a filled ring if `closed`, thickened by `r`.
pub struct Art {
    /// The drawing, or the footprint it belongs to.
    pub item: Item,
    pub layer: LayerId,
    /// Drawings have no net, but in a footprint they take the net of the pad they touch.
    pub net: Option<NetName>,
    pub pts: Vec<Pt>,
    pub closed: bool,
    pub r: f64,
    /// A stroke of a letter.
    pub text: bool,
}
impl Art {
    pub(crate) fn shape(&self) -> Shape {
        let (pts, net) = (self.pts.clone(), self.net.clone());
        Shape::new(pts, self.closed, self.r, bit(self.layer), net)
    }
}
/// Core and radius of each piece. Holes in a polygon count as copper.
fn pieces(d: &Drawing) -> Vec<(Vec<Pt>, bool, f64)> {
    let pen = |width: i64| width as f64 / 2.0;
    // The Gerber files draw a line without a width as 0.1 mm.
    let line = if d.width.0 > 0 { d.width.0 } else { 100_000 };
    match &d.kind {
        DrawingKind::Seg(s) => vec![(flatten(s), false, pen(line))],
        DrawingKind::Circle { c, r } if d.width.0 <= 0 => vec![(vec![*c], false, r.0 as f64)],
        DrawingKind::Circle { c, r } => vec![(circle(*c, *r), false, pen(line))],
        DrawingKind::Poly(p) if p.outer.len() > 2 => {
            vec![(p.outer.clone(), true, pen(d.width.0.max(0)))]
        }
        DrawingKind::Poly(_) => vec![],
        DrawingKind::Text {
            at,
            text,
            height,
            rot,
        } => {
            let width = if d.width.0 > 0 {
                d.width.0
            } else {
                height.0 / 100 * 15
            };
            cc_fab::font::strokes(
                text,
                *at,
                *height,
                *rot,
                [B_CU, B_SILK, B_MASK].contains(&d.layer),
            )
            .iter()
            .map(|s| (flatten(s), false, pen(width)))
            .collect()
        }
    }
}
/// The outer layer on which a drawing or a pad ends up when its part is on the back.
pub(crate) fn other_side(l: LayerId, back: bool) -> LayerId {
    match l {
        F_CU if back => B_CU,
        B_CU if back => F_CU,
        F_MASK | B_MASK | F_SILK | B_SILK if back => LayerId(l.0 ^ 1),
        _ => l,
    }
}
/// All drawn copper of the board.
pub fn art(b: &Board) -> Vec<Art> {
    art_on(b, |l| l <= B_CU)
}
/// Everything that is drawn on some of the layers.
pub(crate) fn art_on(b: &Board, on: impl Fn(LayerId) -> bool) -> Vec<Art> {
    let make = |item: &Item, layer, text| {
        let item = item.clone();
        move |(pts, closed, r)| Art {
            item: item.clone(),
            layer,
            net: None,
            pts,
            closed,
            r,
            text,
        }
    };
    let mut out = Vec::new();
    for (id, d) in b.drawings.iter().filter(|(_, d)| on(d.layer)) {
        let item = Item::BoardShape(*id);
        let text = matches!(d.kind, DrawingKind::Text { .. });
        out.extend(pieces(d).into_iter().map(make(&item, d.layer, text)));
    }
    let mut copper: Vec<LayerId> = b
        .layers
        .iter()
        .filter(|l| l.kind == LayerKind::Copper)
        .map(|l| l.id)
        .collect();
    copper.sort();
    copper.dedup();
    for (id, f) in &b.footprints {
        let mut own: Vec<Art> = Vec::new();
        for d in f.footprint.drawings.iter().filter(|d| on(d.layer)) {
            // On the back the copper layers swap from the outside in.
            let layer = match copper.iter().position(|l| *l == d.layer) {
                Some(i) if f.back => copper[copper.len() - 1 - i],
                _ => other_side(d.layer, f.back),
            };
            let mut d = Drawing { layer, ..d.clone() };
            let text = if let DrawingKind::Text { at, rot, .. } = &mut d.kind {
                let turn = i64::from(rot.0) * if f.back { -1 } else { 1 };
                let r = (i64::from(f.rot.0) + turn).rem_euclid(360_000) as i32;
                // Text that ends up upside down is turned by half a turn.
                let upside = (90_001..=270_000).contains(&r);
                *rot = Angle(if upside { r - 180_000 } else { r });
                *at = place(*at, f.at, f.rot, f.back);
                true
            } else {
                false
            };
            let mut parts = pieces(&d);
            if !text {
                let points = parts.iter_mut().flat_map(|p| &mut p.0);
                points.for_each(|p| *p = place(*p, f.at, f.rot, f.back));
            }
            let item = Item::Footprint(*id);
            own.extend(parts.into_iter().map(make(&item, layer, text)));
        }
        join_pads(f, &mut own);
        out.extend(own);
    }
    out
}
/// The net spreads from the pads over every drawing they touch, directly or through other drawings.
fn join_pads(f: &Placed, own: &mut [Art]) {
    if own.is_empty() {
        return;
    }
    let mut reached: Vec<Shape> = f.footprint.pads.iter().map(|p| pad_shape(f, p)).collect();
    reached.retain(|s| s.net.is_some());
    while let Some(from) = reached.pop() {
        for a in own.iter_mut().filter(|a| a.net.is_none()) {
            let s = a.shape();
            if s.mask & from.mask != 0 && s.gap(&from) <= EPS {
                a.net.clone_from(&from.net);
                reached.push(a.shape());
            }
        }
    }
}
/// A text is many strokes: keep one finding for each pair of items, a short before a missing clearance.
pub(crate) fn merge_findings(found: Vec<Finding>) -> Vec<Finding> {
    let mut seen: BTreeMap<(String, Vec<Item>), usize> = BTreeMap::new();
    let mut out: Vec<Finding> = Vec::new();
    for f in found {
        let drawn = |i: &Item| matches!(i, Item::BoardShape(_) | Item::Footprint(_));
        if !f.subjects.iter().any(drawn) {
            out.push(f);
            continue;
        }
        let kind = if f.code == "short" {
            "clearance"
        } else {
            &f.code
        };
        match seen.entry((kind.into(), f.subjects.clone())) {
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert(out.len());
                out.push(f);
            }
            std::collections::btree_map::Entry::Occupied(e) => {
                if f.code == "short" && out[*e.get()].code != "short" {
                    out[*e.get()] = f;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(layer: LayerId, at: Pt) -> Drawing {
        let kind = DrawingKind::Text {
            at,
            text: "GR4".into(),
            height: Nm::mm(2.0),
            rot: Angle(30_000),
        };
        let width = Nm(0);
        Drawing { layer, width, kind }
    }
    fn line(a: Pt, b: Pt) -> Drawing {
        Drawing {
            layer: F_CU,
            width: Nm::mm(0.2),
            kind: DrawingKind::Seg(Seg::Line { a, b }),
        }
    }
    fn track(net: &str, layer: LayerId, y: f64) -> Track {
        Track {
            net: Some(NetName(net.into())),
            layer,
            width: Nm::mm(0.2),
            seg: Seg::Line {
                a: Pt::mm(2.0, y),
                b: Pt::mm(28.0, y),
            },
            locked: false,
        }
    }
    fn board() -> Board {
        let layer = |id: LayerId| Layer {
            id,
            name: format!("L{}", id.0),
            kind: LayerKind::Copper,
            thickness: Nm(35_000),
            epsilon_r: None,
        };
        let outer = [(0.0, 0.0), (30.0, 0.0), (30.0, 20.0), (0.0, 20.0)];
        Board {
            layers: [F_CU, LayerId(1), LayerId(2), B_CU].map(layer).to_vec(),
            outline: vec![Drawing {
                layer: EDGE,
                width: Nm(0),
                kind: DrawingKind::Poly(Poly {
                    outer: outer.map(|(x, y)| Pt::mm(x, y)).to_vec(),
                    holes: vec![],
                }),
            }],
            ..Default::default()
        }
    }
    fn found(b: Board) -> Vec<(String, Vec<Item>)> {
        let p = Project {
            board: Some(b),
            ..Default::default()
        };
        let all = Drc::new(&p).check(&Cancel::default());
        all.into_iter().map(|f| (f.code, f.subjects)).collect()
    }
    fn footprint(drawings: Vec<Drawing>) -> Placed {
        let pad = |n: &str, x| Pad {
            margin: Default::default(),
            number: n.into(),
            at: Pt::mm(x, 0.0),
            rot: Angle(0),
            size: Pt::mm(1.0, 1.0),
            shape: PadShape::Rect,
            drill: None,
            layers: vec![F_CU],
        };
        Placed {
            symbol: None,
            designator: "NT1".into(),
            footprint: Footprint {
                pads: vec![pad("1", -3.0), pad("2", 3.0)],
                drawings,
                ..Default::default()
            },
            at: Pt::mm(15.0, 10.0),
            rot: Angle(0),
            back: false,
            locked: false,
            nets: [("1", "A"), ("2", "B")]
                .map(|(k, n)| (k.to_string(), NetName(n.into())))
                .into(),
            not_fitted: false,
            value: String::new(),
        }
    }

    #[test]
    fn text_over_a_track_is_one_short() {
        let mut b = board();
        b.drawings
            .insert(ShapeId(1), text(F_CU, Pt::mm(15.0, 10.0)));
        b.tracks.insert(TrackId(1), track("A", F_CU, 10.0));
        let items = vec![Item::Track(TrackId(1)), Item::BoardShape(ShapeId(1))];
        assert_eq!(found(b.clone()), [("short".to_string(), items.clone())]);
        // The highest point of the strokes decides, exactly.
        let top = art(&b)
            .iter()
            .map(|a| a.shape().lo[1])
            .fold(f64::MAX, f64::min);
        let at = |y: f64| {
            let mut b = b.clone();
            b.tracks.insert(TrackId(1), track("A", F_CU, y / 1e6));
            found(b)
        };
        assert!(at(top - 300_001.0).is_empty());
        assert_eq!(at(top - 200_000.0), [("clearance".to_string(), items)]);
        b.tracks.insert(TrackId(1), track("A", B_CU, 10.0));
        assert!(found(b).is_empty());
    }
    #[test]
    fn footprint_copper_belongs_to_its_pads() {
        // From pad 1 through a second line, close to pad 2 but not on it.
        let lines = vec![
            line(Pt::mm(0.0, 0.0), Pt::mm(2.0, 0.0)),
            line(Pt::mm(-3.0, 0.0), Pt::mm(0.0, 0.0)),
        ];
        let mut b = board();
        b.footprints.insert(FootprintId(1), footprint(lines));
        let a = art(&b);
        assert!(a.iter().all(|a| a.net == Some(NetName("A".into()))));
        assert!(found(b.clone()).is_empty());
        let mut t = track("A", F_CU, 10.0);
        t.seg = Seg::Line {
            a: Pt::mm(14.0, 5.0),
            b: Pt::mm(14.0, 15.0),
        };
        b.tracks.insert(TrackId(1), t.clone());
        assert!(found(b.clone()).is_empty());
        t.net = Some(NetName("C".into()));
        b.tracks.insert(TrackId(1), t);
        let items = vec![Item::Track(TrackId(1)), Item::Footprint(FootprintId(1))];
        assert_eq!(found(b), [("short".to_string(), items)]);
    }
    /// Every stroke must be in the Gerber file of its layer.
    #[test]
    fn strokes_are_those_of_the_gerber_files() {
        for (back, rot) in [(false, 0), (false, 120_000), (true, 0), (true, 200_000)] {
            let mut b = board();
            let mut inner = text(LayerId(1), Pt::mm(0.0, -4.0));
            inner.width = Nm::mm(0.4);
            let mut f = footprint(vec![text(F_CU, Pt::mm(0.0, 3.0)), inner]);
            (f.back, f.rot) = (back, Angle(rot));
            b.footprints.insert(FootprintId(1), f);
            b.drawings.insert(ShapeId(1), text(B_CU, Pt::mm(5.0, 5.0)));
            let all = art(&b);
            let p = Project {
                board: Some(b),
                ..Default::default()
            };
            let files = cc_fab::gerbers(&p).unwrap();
            assert!(all.len() > 20);
            for a in all {
                let n = [F_CU, LayerId(1), LayerId(2), B_CU]
                    .iter()
                    .position(|l| *l == a.layer);
                let name = format!("copper-L{}.gbr", n.unwrap() + 1);
                let file = files.iter().find(|f| f.0 == name).unwrap();
                let xy = |p: Pt| format!("X{}Y{}", p.x.0, -p.y.0);
                let want = format!("{}D02*\nG01*\n{}D01*", xy(a.pts[0]), xy(a.pts[1]));
                let file = String::from_utf8_lossy(&file.1);
                assert!(file.contains(&want), "{want} is not in {name}");
                let pen = format!("C,{:.6}*%", a.r * 2.0 / 1e6);
                assert!(file.contains(&pen), "{pen} is not in {name}");
            }
        }
    }
}
