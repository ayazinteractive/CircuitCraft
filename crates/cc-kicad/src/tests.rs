use super::*;
const SHARE: &str = "/Applications/KiCad/KiCad.app/Contents/SharedSupport";

#[test]
fn symbol_y_flip_and_extends() {
    let parts = parse_symbols(
        r#"(kicad_symbol_lib (symbol "A" (property "Reference" "R")
 (symbol "A_1_1" (rectangle (start -1 -2) (end 1 2) (stroke (width 0.2)) (fill (type none)))
  (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))))
 (symbol "B" (extends "A") (property "Value" "b\"x")))"#,
    )
    .unwrap();
    let b = &parts[1];
    assert_eq!(
        (b.prefix.as_str(), b.fields["Value"].as_str()),
        ("R", "b\"x")
    );
    assert_eq!(b.pins[0].at, Pt::mm(0.0, -3.81));
    // The top pin points up, away from the body.
    assert_eq!(b.pins[0].dir, Angle(90_000));
    let stem = DrawingKind::Seg(Seg::Line {
        a: Pt::mm(0.0, -3.81),
        b: Pt::mm(0.0, -2.54),
    });
    assert_eq!(b.drawings.len(), 5);
    assert_eq!(b.drawings[4].kind, stem);
}
#[test]
fn hostile_input_is_an_error() {
    for s in ["", "(", ")", "(a", "(a \"x", "(a) b", &"(".repeat(100_000)] {
        assert!(parse_symbols(s).is_err() && parse_footprint(s).is_err());
    }
    assert!(
        parse_symbols(r#"(kicad_symbol_lib (symbol "A" (extends "A")))"#).is_err(),
        "cycle"
    );
}
#[test]
fn local_kicad_libraries() {
    let Ok(s) = std::fs::read_to_string(format!("{SHARE}/symbols/Device.kicad_sym")) else {
        return;
    };
    let parts = parse_symbols(&s).unwrap();
    let r = parts.iter().find(|p| p.name == "R").unwrap();
    assert_eq!((r.pins.len(), r.prefix.as_str()), (2, "R"));
    for e in std::fs::read_dir(format!("{SHARE}/footprints/Resistor_SMD.pretty")).unwrap() {
        let f = parse_footprint(&std::fs::read_to_string(e.unwrap().path()).unwrap()).unwrap();
        assert!(!f.pads.is_empty() && !f.drawings.is_empty(), "{}", f.name);
    }
}
#[test]
fn holes_are_bridged_into_one_ring() {
    let sq = |x: i64, y: i64, n: i64| {
        [(0, 0), (n, 0), (n, n), (0, n)]
            .map(|(a, b)| Pt::new(x + a, y + b))
            .to_vec()
    };
    let area = |r: &[Pt]| {
        let pair = |i: usize| (r[i], r[(i + 1) % r.len()]);
        (0..r.len())
            .map(|i| pair(i).0.x.0 * pair(i).1.y.0 - pair(i).1.x.0 * pair(i).0.y.0)
            .sum::<i64>()
            / 2
    };
    // Two holes on the same row: the left one is bridged to the right one.
    let reversed = |mut r: Vec<Pt>| {
        r.reverse();
        r
    };
    let mut p = Poly {
        outer: sq(0, 0, 100),
        holes: vec![reversed(sq(10, 40, 20)), reversed(sq(50, 45, 20))],
    };
    let r = bridged(&p).unwrap();
    assert_eq!((r.len(), area(&r)), (4 + 2 * 7, 10_000 - 800));
    p.holes.push(sq(200, 0, 5));
    assert!(bridged(&p).is_err());
}
#[test]
fn writes_board() {
    let fp = parse_footprint(
        r#"(footprint "R" (fp_line (start -0.2 -0.6) (end 0.2 -0.6) (stroke (width 0.12)) (layer "F.SilkS"))
 (pad "1" smd roundrect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25))
 (pad "2" thru_hole circle (at 2 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask")))"#,
    )
    .unwrap();
    assert_eq!(
        fp.pads[0].shape,
        PadShape::RoundRect {
            radius: Nm(200_000)
        }
    );
    let n = || Some(NetName("A\"1".into()));
    let mut b = Board::default();
    let corners = [(0., 0.), (30., 0.), (30., 20.), (0., 20.)].map(|(x, y)| Pt::mm(x, y));
    b.outline = ring(corners.to_vec(), false)
        .into_iter()
        .map(|kind| Drawing {
            layer: EDGE,
            width: Nm(100_000),
            kind,
        })
        .collect();
    for (i, back) in [(1, false), (2, true)] {
        b.footprints.insert(
            FootprintId(i),
            Placed {
                symbol: None,
                designator: format!("R{i}"),
                footprint: fp.clone(),
                at: Pt::mm(10.0 * i as f64, 10.0),
                rot: Angle(90_000),
                back,
                locked: false,
                nets: BTreeMap::from([("2".into(), NetName("A\"1".into()))]),
            },
        );
    }
    // 90 degrees: local (2,0) -> (0,-2); on the back (-2,0) -> (0,2).
    for (i, a, c) in [
        (1, Pt::mm(10., 8.), Pt::mm(15., 8.)),
        (2, Pt::mm(15., 8.), Pt::mm(20., 12.)),
    ] {
        b.tracks.insert(
            TrackId(i),
            Track {
                net: n(),
                layer: if i == 1 { F_CU } else { B_CU },
                width: Nm(250_000),
                seg: Seg::Line { a, b: c },
                locked: false,
            },
        );
    }
    b.vias.insert(
        ViaId(1),
        Via {
            net: n(),
            at: Pt::mm(15., 8.),
            size: Nm(600_000),
            drill: Nm(300_000),
            from: F_CU,
            to: B_CU,
            locked: false,
        },
    );
    b.zones.insert(
        ZoneId(1),
        Zone {
            net: n(),
            layers: vec![B_CU],
            outline: [(1., 1.), (29., 1.), (29., 19.), (1., 19.)]
                .map(|(x, y)| Pt::mm(x, y))
                .to_vec(),
            priority: 0,
            keepout: false,
            fill: [(
                B_CU,
                vec![Poly {
                    outer: [(2., 2.), (5., 2.), (5., 5.)]
                        .map(|(x, y)| Pt::mm(x, y))
                        .to_vec(),
                    holes: vec![],
                }],
            )]
            .into(),
            filled_at: Some(1),
        },
    );
    let mut p = Project {
        board: Some(b),
        ..Project::default()
    };
    let s = write_pcb(&p).unwrap();
    let root = sexp::parse(&s).unwrap();
    assert_eq!(root.all("segment").count(), 2);
    assert_eq!(root.all("gr_line").count(), 4);
    assert_eq!(root.all("net").last().unwrap().arg(2), "A\"1");
    let back = root.all("footprint").nth(1).unwrap();
    assert_eq!(back.need("layer").unwrap().arg(1), "B.Cu");
    assert_eq!(
        back.all("pad").nth(1).unwrap().pt_of("at").unwrap(),
        Pt::mm(-2., 0.)
    );
    let filled = root.need("zone").unwrap().need("filled_polygon").unwrap();
    assert_eq!(filled.need("layer").unwrap().arg(1), "B.Cu");
    assert_eq!(points(filled).unwrap().len(), 3);
    for z in p.board.as_mut().unwrap().zones.values_mut() {
        z.filled_at = None;
    }
    assert!(!write_pcb(&p).unwrap().contains("filled_polygon"));
    if let Ok(path) = std::env::var("CC_KICAD_OUT") {
        std::fs::write(path, s).unwrap();
    }
}
