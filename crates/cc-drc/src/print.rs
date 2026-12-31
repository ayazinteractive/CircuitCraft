//! What is printed on the board: the openings of the solder mask, and the silkscreen. All warnings.
//!
//! The openings are those of the Gerber files (`cc_fab::common::opening`).
use super::*;
use cc_fab::common::{HEIGHT, designators, opening};

/// Smaller text cannot be read once it is printed; the usual limits of a board house.
pub const SILK_HEIGHT: Nm = Nm(800_000);
pub const SILK_PEN: Nm = Nm(80_000);

struct Opening {
    shape: Shape,
    /// None for a drawing on the mask layer.
    of: Option<Of>,
    /// A hole without copper: nothing there can be joined by solder.
    bare: bool,
}
/// The pad or via that is open.
struct Of {
    item: Item,
    /// Findings are gathered by part, and by via.
    group: Item,
    title: String,
}
/// Front and back.
const SIDES: [(LayerId, LayerId, LayerId); 2] = [(F_MASK, F_SILK, F_CU), (B_MASK, B_SILK, B_CU)];

fn tree<'a>(shapes: impl Iterator<Item = &'a Shape>) -> RTree<Node> {
    let node = |(i, s): (usize, &Shape)| Node::new(Rectangle::from_corners(s.lo, s.hi), i);
    RTree::bulk_load(shapes.enumerate().map(node).collect())
}
fn near<'a>(tree: &'a RTree<Node>, s: &Shape, k: f64) -> impl Iterator<Item = usize> + 'a {
    let window = AABB::from_corners([s.lo[0] - k, s.lo[1] - k], [s.hi[0] + k, s.hi[1] + k]);
    tree.locate_in_envelope_intersecting(&window)
        .map(|n| n.data)
}
fn openings(
    b: &Board,
    rules: &ViaRules,
    layer: LayerId,
    copper: LayerId,
    drawn: &[Art],
) -> Vec<Opening> {
    let mut out = Vec::new();
    for (id, f) in &b.footprints {
        let on = |l: &LayerId| art::other_side(*l, f.back) == layer;
        for p in f.footprint.pads.iter().filter(|p| p.layers.iter().any(on)) {
            for piece in opening(p, layer) {
                let mut shape = copper_shape(f, &piece);
                shape.mask = bit(copper);
                out.push(Opening {
                    shape,
                    of: Some(Of {
                        item: Item::Pad(*id, p.number.clone()),
                        group: Item::Footprint(*id),
                        title: format!("{}.{}", f.designator, p.number),
                    }),
                    bare: bare_hole(p),
                });
            }
        }
    }
    let side = usize::from(layer == B_MASK);
    let open = b.vias.iter().filter(|(_, v)| rules.of(v).open[side]);
    out.extend(open.map(|(id, v)| Opening {
        shape: Shape {
            mask: bit(copper),
            ..via_shape(v)
        },
        of: Some(Of {
            item: Item::Via(*id),
            group: Item::Via(*id),
            title: "a via".into(),
        }),
        bare: false,
    }));
    out.extend(drawn.iter().filter(|a| a.layer == layer).map(|a| Opening {
        shape: Shape::new(a.pts.clone(), a.closed, a.r, bit(copper), None),
        of: None,
        bare: false,
    }));
    out
}
/// The worst place of each kind and pair of parts, and how many there are: a connector has a hundred equal ones.
type Found = BTreeMap<(&'static str, Vec<Item>), (f64, usize, Finding)>;
fn add(found: &mut Found, code: &'static str, whom: Vec<Item>, gap: f64, f: Finding) {
    let e = found.entry((code, whom)).or_insert((gap, 0, f.clone()));
    e.1 += 1;
    if gap < e.0 {
        (e.0, e.2) = (gap, f);
    }
}
fn warn(code: &str, message: String, at: Pt, subjects: Vec<Item>) -> Finding {
    Finding {
        severity: Severity::Warning,
        ..finding(code, message, at, subjects)
    }
}

impl Drc {
    pub(crate) fn check_print(&self, b: &Board, cancel: &Cancel, out: &mut Vec<Finding>) {
        let drawn = art::art_on(b, |l| [F_MASK, B_MASK, F_SILK, B_SILK].contains(&l));
        let labels = designators(b);
        let rules = self.project.via_rules();
        for (mask, silk, copper) in SIDES {
            let open = openings(b, &rules, mask, copper, &drawn);
            let tree = tree(open.iter().map(|o| &o.shape));
            let mut found = Found::new();
            self.mask(&open, &tree, cancel, &mut found);
            self.silk(b, silk, &open, &tree, (&drawn, &labels), cancel, &mut found);
            if cancel.is_cancelled() {
                return;
            }
            out.extend(found.into_values().map(|(_, n, mut f)| {
                if mask == B_MASK {
                    f.message += ", on the back";
                }
                if n > 1 {
                    f.message += &format!(" ({n} such places)");
                }
                f
            }));
        }
        self.small_text(b, out);
    }
    fn mask(&self, open: &[Opening], tree: &RTree<Node>, cancel: &Cancel, found: &mut Found) {
        let least = self.base.mask.unwrap_or_default().0 as f64;
        let name = |n: &Option<NetName>| n.as_ref().map_or("no net".into(), |n| n.0.clone());
        let compared: std::collections::BTreeSet<&Item> = open
            .iter()
            .filter_map(|o| Some(&o.of.as_ref()?.item))
            .collect();
        for (i, o) in open.iter().enumerate() {
            if cancel.is_cancelled() {
                return;
            }
            let Some(own) = &o.of else {
                self.window(o, open, tree, found);
                continue;
            };
            for k in near(tree, &o.shape, least).filter(|k| *k > i) {
                let x = &open[k];
                let Some(other) = &x.of else { continue };
                // Pieces of one pad, and pads that are one connection.
                if own.item == other.item || (o.shape.net.is_some() && o.shape.net == x.shape.net) {
                    continue;
                }
                let gap = o.shape.gap(&x.shape);
                let at = o.shape.meet(x.shape.lo, x.shape.hi);
                let subjects = vec![own.item.clone(), other.item.clone()];
                let whom = vec![own.group.clone(), other.group.clone()];
                let (p, q) = (&own.title, &other.title);
                if gap <= EPS {
                    if !o.bare && !x.bare {
                        let m = format!(
                            "The solder mask openings of {p} ({}) and {q} ({}) are one: solder can join them",
                            name(&o.shape.net),
                            name(&x.shape.net)
                        );
                        let f = warn("mask-bridge", m, at, subjects);
                        add(found, "mask-bridge", whom, gap, f);
                    }
                } else if gap + EPS < least {
                    let m = format!(
                        "Solder mask between {p} and {q} is {:.4} mm wide, at least {} mm stay on the board",
                        gap / 1e6,
                        least / 1e6
                    );
                    let f = warn("mask-sliver", m, at, subjects);
                    add(found, "mask-sliver", whom, gap, f);
                }
            }
            if o.bare {
                continue;
            }
            // Copper of another net that lies open beside it. Other pads and open vias have been compared above.
            for (item, s, gap) in self.under(&o.shape) {
                if s.net == o.shape.net
                    || matches!(item, Item::Pad(..) | Item::Footprint(_))
                    || compared.contains(item)
                {
                    continue;
                }
                let m = format!(
                    "The solder mask opening of {} ({}) also bares copper of {}",
                    own.title,
                    name(&o.shape.net),
                    name(&s.net)
                );
                let at = o.shape.meet(s.lo, s.hi);
                let whom = vec![own.group.clone(), item.clone()];
                let f = warn("mask-bridge", m, at, vec![own.item.clone(), item.clone()]);
                add(found, "mask-bridge", whom, gap, f);
            }
        }
    }
    /// Copper that reaches into the opening.
    fn under<'a>(&'a self, o: &'a Shape) -> impl Iterator<Item = (&'a Item, &'a Shape, f64)> + 'a {
        near(&self.tree, o, 0.0).filter_map(|i| {
            let (item, s) = &self.shapes[i];
            let gap = (s.mask & o.mask != 0).then(|| s.gap(o))?;
            (gap < -EPS).then_some((item, s, gap))
        })
    }
    /// A drawing on the mask layer is there to bare copper, but not of two nets.
    fn window(&self, o: &Opening, open: &[Opening], tree: &RTree<Node>, found: &mut Found) {
        let pads = near(tree, &o.shape, 0.0).filter_map(|k| {
            let of = open[k].of.as_ref()?;
            let hit = !open[k].bare && open[k].shape.gap(&o.shape) < -EPS;
            hit.then(|| (of.item.clone(), &open[k].shape.net))
        });
        let copper = self.under(&o.shape).map(|(i, s, _)| (i.clone(), &s.net));
        let mut nets: BTreeMap<&NetName, Item> = BTreeMap::new();
        for (item, net) in pads.chain(copper) {
            if let Some(n) = net {
                nets.entry(n).or_insert(item);
            }
        }
        let mut two = nets.into_iter();
        if let (Some((a, x)), Some((c, y))) = (two.next(), two.next()) {
            let m = format!(
                "A drawing on the solder mask bares copper of {} and {}",
                a.0, c.0
            );
            let subjects = vec![x, y];
            let f = warn("mask-bridge", m, o.shape.center(), subjects.clone());
            add(found, "mask-bridge", subjects, 0.0, f);
        }
    }

    /// Lines of a footprint are not checked against the board edge: connectors reach over it on purpose. On the 19 board
    /// templates of KiCad 10 that were all 10 findings of this kind.
    #[allow(clippy::too_many_arguments)]
    fn silk(
        &self,
        b: &Board,
        layer: LayerId,
        open: &[Opening],
        tree: &RTree<Node>,
        (drawn, labels): (&[Art], &[(FootprintId, Pt)]),
        cancel: &Cancel,
        found: &mut Found,
    ) {
        let edges: Vec<Shape> = self
            .edges
            .iter()
            .map(|(a, b)| Shape::new(vec![*a, *b], false, 0.0, 0, None))
            .collect();
        let edge_tree = super::print::tree(edges.iter());
        let mut one = |item: &Item, what: &str, text: bool, s: &Shape| {
            let part = match item {
                Item::Footprint(id) => Some(*id),
                _ => None,
            };
            for k in near(tree, s, 0.0) {
                let Some(of) = &open[k].of else {
                    continue;
                };
                let gap = s.gap(&open[k].shape);
                if gap < -EPS {
                    let m = format!(
                        "{what} is cut off by the solder mask opening of {}",
                        of.title
                    );
                    let at = s.meet(open[k].shape.lo, open[k].shape.hi);
                    let subjects = vec![item.clone(), of.item.clone()];
                    let whom = vec![item.clone(), of.group.clone()];
                    let f = warn("silk-over-mask", m, at, subjects);
                    add(found, "silk-over-mask", whom, gap, f);
                }
            }
            if !text && part.is_some() {
                return;
            }
            let off = near(&edge_tree, s, 0.0).any(|k| s.gap(&edges[k]) < -EPS);
            let outside = || s.pts.first().is_some_and(|p| !self.on_board(*p));
            // A drawing beside the board is a note to the manufacturer, not cut off.
            if off || (part.is_some() && !self.edges.is_empty() && outside()) {
                let m = format!("{what} is cut off by the board edge");
                let f = warn("silk-over-edge", m, s.center(), vec![item.clone()]);
                add(found, "silk-over-edge", vec![item.clone()], 0.0, f);
            }
        };
        for a in drawn.iter().filter(|a| a.layer == layer) {
            if cancel.is_cancelled() {
                return;
            }
            let what = match (&a.item, a.text) {
                (Item::Footprint(id), text) => {
                    let of = b.footprints.get(id).map_or("", |f| &f.designator);
                    format!("Silkscreen {} of {of}", if text { "text" } else { "line" })
                }
                (_, true) => "Silkscreen text".into(),
                _ => "Silkscreen line".into(),
            };
            one(&a.item, &what, a.text, &a.shape());
        }
        for (id, at) in labels {
            let Some(f) = b.footprints.get(id) else {
                continue;
            };
            if f.back != (layer == B_SILK) || cancel.is_cancelled() {
                continue;
            }
            let r = (HEIGHT.0 / 100 * 15) as f64 / 2.0;
            let what = format!("Designator {}", f.designator);
            for s in cc_fab::font::strokes(&f.designator, *at, HEIGHT, Angle(0), f.back) {
                let s = Shape::new(flatten(&s), false, r, 0, None);
                one(&Item::Footprint(*id), &what, true, &s);
            }
        }
    }
    fn small_text(&self, b: &Board, out: &mut Vec<Finding>) {
        let own = b
            .drawings
            .iter()
            .map(|(id, d)| (Item::BoardShape(*id), None, d));
        let placed = b.footprints.iter().flat_map(|(id, f)| {
            let all = f.footprint.drawings.iter();
            all.map(move |d| (Item::Footprint(*id), Some(f), d))
        });
        for (item, f, d) in own.chain(placed) {
            let DrawingKind::Text {
                at, text, height, ..
            } = &d.kind
            else {
                continue;
            };
            let pen = match d.width.0 {
                1.. => d.width,
                _ => Nm(height.0 / 100 * 15),
            };
            if ![F_SILK, B_SILK].contains(&d.layer) || (*height >= SILK_HEIGHT && pen >= SILK_PEN) {
                continue;
            }
            let m = format!(
                "Silkscreen text {:?} is {} mm high with lines of {} mm, too small to print: at least {} and {} mm",
                text.chars().take(40).collect::<String>(),
                height.to_mm(),
                pen.to_mm(),
                SILK_HEIGHT.to_mm(),
                SILK_PEN.to_mm()
            );
            let at = f.map_or(*at, |f| place(*at, f.at, f.rot, f.back));
            out.push(warn("silk-small", m, at, vec![item]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(n: &str, x: f64, mask: f64) -> Pad {
        Pad {
            number: n.into(),
            at: Pt::mm(x, 0.0),
            rot: Angle(0),
            size: Pt::mm(0.3, 1.0),
            shape: PadShape::Rect,
            drill: None,
            layers: vec![F_CU, F_MASK],
            margin: PadMargin {
                mask: Nm::mm(mask),
                ..Default::default()
            },
        }
    }
    fn part(at: Pt, pads: Vec<Pad>, drawings: Vec<Drawing>) -> Placed {
        let nets = pads
            .iter()
            .map(|p| (p.number.clone(), NetName(p.number.clone())));
        Placed {
            symbol: None,
            designator: "U1".into(),
            nets: nets.collect(),
            footprint: Footprint {
                pads,
                drawings,
                ..Default::default()
            },
            at,
            rot: Angle(0),
            back: false,
            locked: false,
            not_fitted: false,
            value: String::new(),
        }
    }
    fn draw(layer: LayerId, a: Pt, b: Pt) -> Drawing {
        Drawing {
            layer,
            width: Nm::mm(0.12),
            kind: DrawingKind::Seg(Seg::Line { a, b }),
        }
    }
    fn letters(at: Pt, height: f64) -> Drawing {
        Drawing {
            layer: F_SILK,
            width: Nm(0),
            kind: DrawingKind::Text {
                at,
                text: "HH".into(),
                height: Nm::mm(height),
                rot: Angle(0),
            },
        }
    }
    fn project(parts: Vec<Placed>, drawings: Vec<Drawing>) -> Project {
        let square = [(0.0, 0.0), (30.0, 0.0), (30.0, 20.0), (0.0, 20.0)];
        let outer = square.map(|(x, y)| Pt::mm(x, y)).to_vec();
        let b = Board {
            outline: vec![Drawing {
                layer: EDGE,
                width: Nm(0),
                kind: DrawingKind::Poly(Poly {
                    outer,
                    holes: vec![],
                }),
            }],
            footprints: (1..).map(FootprintId).zip(parts).collect(),
            drawings: (1..).map(ShapeId).zip(drawings).collect(),
            ..Default::default()
        };
        Project {
            board: Some(b),
            ..Default::default()
        }
    }
    fn codes(p: &Project) -> Vec<String> {
        let all = Drc::new(p).check(&Cancel::default()).into_iter();
        let printed = all.filter(|f| f.code.starts_with("mask") || f.code.starts_with("silk"));
        printed
            .map(|f| {
                assert_eq!(f.severity, Severity::Warning);
                f.code
            })
            .collect()
    }

    #[test]
    fn openings_that_meet_or_leave_too_little_mask() {
        // Copper 0.2 mm apart.
        let run = |margin: f64, back: bool, same: bool| {
            let pads = vec![
                pad("1", 0.0, margin),
                pad("2", 0.5, margin),
                pad("3", 1.0, margin),
            ];
            let mut f = part(Pt::mm(10.0, 10.0), pads, vec![]);
            f.back = back;
            if same {
                f.nets.values_mut().for_each(|n| n.0 = "GND".into());
            }
            codes(&project(vec![f], vec![]))
        };
        for back in [false, true] {
            assert!(run(0.05, back, false).is_empty());
            assert_eq!(run(0.050_001, back, false), ["mask-sliver"]);
            assert_eq!(run(0.1, back, false), ["mask-bridge"]);
            assert!(run(0.1, back, true).is_empty());
        }
        // The limit is a rule.
        let mut p = project(
            vec![part(
                Pt::mm(10.0, 10.0),
                vec![pad("1", 0.0, 0.0), pad("2", 0.5, 0.0)],
                vec![],
            )],
            vec![],
        );
        let rule = Rule {
            name: "Mask".into(),
            scope: Scope::All,
            limits: Limits {
                mask: Some(Nm::mm(0.25)),
                ..Default::default()
            },
        };
        p.rules.insert(RuleId(1), rule);
        assert_eq!(codes(&p), ["mask-sliver"]);
    }
    #[test]
    fn openings_that_bare_other_copper() {
        let at = Pt::mm(10.0, 10.0);
        let track = |layer| Track {
            net: Some(NetName("X".into())),
            layer,
            width: Nm::mm(0.2),
            seg: Seg::Line {
                a: Pt::mm(10.45, 5.0),
                b: Pt::mm(10.45, 15.0),
            },
            locked: false,
        };
        let mut p = project(vec![part(at, vec![pad("1", 0.0, 0.25)], vec![])], vec![]);
        let tracks = |p: &mut Project, layer| {
            let b = p.board.as_mut().unwrap();
            b.tracks.insert(TrackId(1), track(layer));
        };
        tracks(&mut p, F_CU);
        assert_eq!(codes(&p), ["mask-bridge"]);
        tracks(&mut p, B_CU);
        assert!(codes(&p).is_empty());
        // One window over two nets, and one over a single net.
        for (to, want) in [(10.6, vec!["mask-bridge"]), (10.2, vec![])] {
            let window = draw(F_MASK, Pt::mm(10.0, 10.0), Pt::mm(to, 10.0));
            let pads = vec![pad("1", 0.0, 0.0), pad("2", 0.7, 0.0)];
            let p = project(vec![part(at, pads, vec![])], vec![window]);
            assert_eq!(codes(&p), want);
        }
    }
    #[test]
    fn open_vias_leave_enough_mask_and_no_print() {
        let at = Pt::mm(10.0, 10.0);
        let mut p = project(vec![part(at, vec![pad("1", 0.0, 0.0)], vec![])], vec![]);
        let via = |x: f64, net: &str| Via {
            net: Some(NetName(net.into())),
            at: Pt::mm(x, 10.0),
            size: Nm::mm(0.6),
            drill: Nm::mm(0.3),
            from: F_CU,
            to: B_CU,
            locked: false,
            finish: ViaFinish::default(),
        };
        // 0.05 mm beside the pad, and one far away under a line of the silkscreen.
        let b = p.board.as_mut().unwrap();
        b.vias.insert(ViaId(1), via(10.5, "X"));
        b.vias.insert(ViaId(2), via(20.0, "X"));
        let line = draw(F_SILK, Pt::mm(18.0, 10.0), Pt::mm(22.0, 10.0));
        b.drawings.insert(ShapeId(1), line);
        assert!(codes(&p).is_empty());
        p.board.as_mut().unwrap().finish.vias.back = Some(Cover::Open);
        assert!(codes(&p).is_empty());
        p.board.as_mut().unwrap().finish.vias.front = Some(Cover::Open);
        assert_eq!(codes(&p), ["mask-sliver", "silk-over-mask"]);
        // Closer, the two openings are one; it is said once.
        let vias = |p: &mut Project, v| p.board.as_mut().unwrap().vias.insert(ViaId(1), v);
        vias(&mut p, via(10.4, "X"));
        assert_eq!(codes(&p), ["mask-bridge", "silk-over-mask"]);
        let mut shut = via(10.4, "X");
        shut.finish.front = Some(Cover::Covered);
        vias(&mut p, shut);
        assert_eq!(codes(&p), ["mask-bridge", "silk-over-mask"]);
        // On the net of the pad there is nothing to join.
        vias(&mut p, via(10.4, "1"));
        assert_eq!(codes(&p), ["silk-over-mask"]);
    }
    #[test]
    fn silkscreen_that_is_cut_off_or_too_small() {
        let at = Pt::mm(10.0, 10.0);
        let pads = || vec![pad("1", 0.0, 0.0)];
        let one = |lines: Vec<Drawing>, board: Vec<Drawing>| {
            codes(&project(vec![part(at, pads(), lines)], board))
        };
        assert!(one(vec![letters(Pt::mm(0.0, 4.0), 1.0)], vec![]).is_empty());
        assert_eq!(
            one(vec![letters(Pt::mm(0.0, 0.0), 1.0)], vec![]),
            ["silk-over-mask"]
        );
        assert_eq!(
            one(vec![letters(Pt::mm(0.0, 4.0), 0.7)], vec![]),
            ["silk-small"]
        );
        assert_eq!(
            one(vec![letters(Pt::mm(-10.0, 4.0), 1.0)], vec![]),
            ["silk-over-edge"]
        );
        // Lines of the part itself may cross the edge, those of the board may not.
        let over = |d: Pt| draw(F_SILK, Pt::mm(-1.0, 0.0) + d, Pt::mm(1.0, 0.0) + d);
        assert!(one(vec![over(Pt::mm(-10.0, 0.0))], vec![]).is_empty());
        assert_eq!(one(vec![over(Pt::default())], vec![]), ["silk-over-mask"]);
        assert_eq!(one(vec![], vec![over(at)]), ["silk-over-mask"]);
        assert_eq!(
            one(vec![], vec![over(Pt::mm(0.0, 10.0))]),
            ["silk-over-edge"]
        );
        assert!(one(vec![], vec![letters(Pt::mm(40.0, 5.0), 1.0)]).is_empty());
        // The back does not matter on the front.
        let mut below = over(at);
        below.layer = B_SILK;
        assert!(one(vec![], vec![below]).is_empty());
    }
    #[test]
    fn a_large_board_is_quick() {
        let parts = (0..500).map(|i| {
            let at = Pt::mm(f64::from(i % 25) * 12.0, f64::from(i / 25) * 12.0);
            let pads = (0..10).map(|k| pad(&k.to_string(), f64::from(k) * 0.5, 0.06));
            part(at, pads.collect(), vec![letters(Pt::mm(0.0, 4.0), 1.0)])
        });
        let p = project(parts.collect(), vec![]);
        let drc = Drc::new(&p);
        let start = std::time::Instant::now();
        let mut out = Vec::new();
        drc.check_print(p.board.as_ref().unwrap(), &Cancel::default(), &mut out);
        println!("{} findings in {:?}", out.len(), start.elapsed());
        assert_eq!(out.iter().filter(|f| f.code == "mask-sliver").count(), 500);
        assert!(start.elapsed().as_secs() < 20);
    }
}
