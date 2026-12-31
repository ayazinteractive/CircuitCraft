//! Built-in parts and sample projects.
use crate::*;
/// Schematic grid (50 mil).
const G: i64 = 1_270_000;
const F_COURTYARD: LayerId = LayerId(47);

/// Fixed id derived from the name (FNV-1a 128).
pub fn part_id(name: &str) -> PartId {
    PartId(
        name.bytes()
            .fold(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d, |h, b| {
                (h ^ u128::from(b)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b)
            }),
    )
}
/// Point in tenths of the grid.
fn t(x: i64, y: i64) -> Pt {
    Pt::new(x * G / 10, y * G / 10)
}
fn draw(layer: LayerId, width: i64, kind: DrawingKind) -> Drawing {
    Drawing {
        layer,
        width: Nm(width),
        kind,
    }
}
fn path(layer: LayerId, width: i64, p: &[Pt]) -> Vec<Drawing> {
    p.windows(2)
        .map(|w| {
            draw(
                layer,
                width,
                DrawingKind::Seg(Seg::Line { a: w[0], b: w[1] }),
            )
        })
        .collect()
}
fn rect(layer: LayerId, width: i64, a: Pt, b: Pt) -> Vec<Drawing> {
    let (ab, ba) = (Pt { x: b.x, y: a.y }, Pt { x: a.x, y: b.y });
    path(layer, width, &[a, ab, b, ba, a])
}
/// Symbol line.
fn sym(p: &[(i64, i64)]) -> Vec<Drawing> {
    let p: Vec<Pt> = p.iter().map(|&(x, y)| t(x, y)).collect();
    path(LayerId(0), 150_000, &p)
}
fn circle(x: i64, y: i64, r: i64) -> Vec<Drawing> {
    let kind = DrawingKind::Circle {
        c: t(x, y),
        r: Nm(r * G / 10),
    };
    vec![draw(LayerId(0), 150_000, kind)]
}
/// Position in grid units, direction away from the body (degrees).
fn pin(number: &str, name: &str, x: i64, y: i64, deg: i32, kind: PinKind) -> Pin {
    Pin {
        unit: 0,
        hidden: false,
        number: number.into(),
        name: name.into(),
        at: Pt::new(x * G, y * G),
        dir: Angle(deg * 1000),
        kind,
    }
}
fn pad(number: usize, x: f64, y: f64, w: f64, h: f64) -> Pad {
    Pad {
        margin: Default::default(),
        number: number.to_string(),
        at: Pt::mm(x, y),
        rot: Angle(0),
        size: Pt::mm(w, h),
        shape: PadShape::Rect,
        drill: None,
        layers: vec![F_CU, F_MASK, F_PASTE],
    }
}
fn footprint(name: &str, pads: Vec<Pad>, half: (f64, f64), silk: &[Pt], height: f64) -> Footprint {
    let mut drawings = rect(
        F_COURTYARD,
        50_000,
        Pt::mm(-half.0, -half.1),
        Pt::mm(half.0, half.1),
    );
    drawings.extend(path(F_SILK, 150_000, silk));
    Footprint {
        name: name.into(),
        pads,
        drawings,
        height: Nm::mm(height),
        models: Vec::new(),
    }
}
fn chip() -> Footprint {
    let pads = vec![pad(1, -0.95, 0.0, 1.0, 1.45), pad(2, 0.95, 0.0, 1.0, 1.45)];
    let silk = [Pt::mm(-0.2, -0.7), Pt::mm(0.2, -0.7)];
    footprint("0805", pads, (1.7, 1.0), &silk, 0.6)
}
fn sot23() -> Footprint {
    let pads = vec![
        pad(1, -0.95, 1.0, 0.8, 0.9),
        pad(2, 0.95, 1.0, 0.8, 0.9),
        pad(3, 0.0, -1.0, 0.8, 0.9),
    ];
    let silk = [Pt::mm(-0.4, 0.0), Pt::mm(0.4, 0.0)];
    footprint("SOT-23", pads, (1.7, 1.75), &silk, 1.1)
}
fn soic8() -> Footprint {
    let pads = (0..8u8)
        .map(|i| {
            let (x, row) = if i < 4 { (-2.7, i) } else { (2.7, 7 - i) };
            let y = f64::from(row) * 1.27 - 1.905;
            pad(usize::from(i) + 1, x, y, 1.55, 0.6)
        })
        .collect();
    let silk = [Pt::mm(-1.5, -2.45), Pt::mm(1.5, -2.45)];
    footprint("SOIC-8", pads, (3.75, 2.75), &silk, 1.75)
}
fn header() -> Footprint {
    let pads = [(1, -1.27, PadShape::Rect), (2, 1.27, PadShape::Round)]
        .into_iter()
        .map(|(n, x, shape)| Pad {
            shape,
            drill: Some(Drill {
                size: Pt::mm(1.0, 1.0),
                plated: true,
            }),
            layers: vec![F_CU, B_CU, F_MASK, B_MASK],
            ..pad(n, x, 0.0, 1.7, 1.7)
        })
        .collect();
    let silk = [Pt::mm(-2.54, -1.35), Pt::mm(2.54, -1.35)];
    footprint("HDR-1x02", pads, (2.8, 1.6), &silk, 8.5)
}
fn part(
    name: &str,
    prefix: &str,
    value: &str,
    pins: Vec<Pin>,
    drawings: Vec<Drawing>,
    footprint: Option<Footprint>,
    spice: Option<(char, &[&str], Option<&str>)>,
) -> Part {
    Part {
        name: name.into(),
        prefix: prefix.into(),
        pins,
        drawings,
        footprint,
        spice: spice.map(|(element, nodes, card)| SpiceModel {
            element,
            nodes: nodes.iter().map(|n| n.to_string()).collect(),
            card: card.map(Into::into),
        }),
        fields: BTreeMap::from([("value".into(), value.into())]),
        ..Part::default()
    }
}

/// R, C, L, V, I, GND, VCC, D, LED, NPN, PNP, NMOS, opamp; with their footprints.
pub fn parts() -> Vec<Part> {
    use PinKind::*;
    let two = |top: (&str, &str), bottom: (&str, &str)| {
        vec![
            pin(top.0, top.1, 0, -2, 90, Passive),
            pin(bottom.0, bottom.1, 0, 2, 270, Passive),
        ]
    };
    let plain = || two(("1", "1"), ("2", "2"));
    let source = || two(("1", "+"), ("2", "-"));
    // Diode: 1 cathode, 2 anode; the anode is on top.
    let diode = || two(("2", "A"), ("1", "K"));
    let diode_body = || {
        [
            sym(&[(0, -20), (0, -6)]),
            sym(&[(-7, -6), (7, -6), (0, 6), (-7, -6)]),
            sym(&[(-7, 6), (7, 6)]),
            sym(&[(0, 6), (0, 20)]),
        ]
        .concat()
    };
    let source_body = || {
        [
            sym(&[(0, -20), (0, -10)]),
            circle(0, 0, 10),
            sym(&[(0, 10), (0, 20)]),
        ]
        .concat()
    };
    // SOT-23: 1 base/gate, 2 emitter/source, 3 collector/drain.
    let bjt = |top: (&str, &str), bottom: (&str, &str)| {
        vec![
            pin("1", "B", -2, 0, 180, Input),
            pin(top.0, top.1, 1, -2, 90, Passive),
            pin(bottom.0, bottom.1, 1, 2, 270, Passive),
        ]
    };
    let bjt_body = |arrow: &[(i64, i64)]| {
        [
            sym(&[(-20, 0), (0, 0)]),
            sym(&[(0, -8), (0, 8)]),
            sym(&[(0, -3), (10, -10), (10, -20)]),
            sym(&[(0, 3), (10, 10), (10, 20)]),
            sym(arrow),
        ]
        .concat()
    };
    vec![
        part(
            "R",
            "R",
            "1k",
            plain(),
            [
                sym(&[(0, -20), (0, -12)]),
                sym(&[(-5, -12), (5, -12), (5, 12), (-5, 12), (-5, -12)]),
                sym(&[(0, 12), (0, 20)]),
            ]
            .concat(),
            Some(chip()),
            Some(('R', &["1", "2"], None)),
        ),
        part(
            "C",
            "C",
            "100n",
            plain(),
            [
                sym(&[(0, -20), (0, -2)]),
                sym(&[(-8, -2), (8, -2)]),
                sym(&[(-8, 2), (8, 2)]),
                sym(&[(0, 2), (0, 20)]),
            ]
            .concat(),
            Some(chip()),
            Some(('C', &["1", "2"], None)),
        ),
        part(
            "L",
            "L",
            "10u",
            plain(),
            [
                sym(&[(0, -20), (0, -12)]),
                [-8, 0, 8]
                    .into_iter()
                    .map(|y| {
                        let seg = Seg::Arc {
                            a: t(0, y - 4),
                            mid: t(4, y),
                            b: t(0, y + 4),
                        };
                        draw(LayerId(0), 150_000, DrawingKind::Seg(seg))
                    })
                    .collect(),
                sym(&[(0, 12), (0, 20)]),
            ]
            .concat(),
            Some(chip()),
            Some(('L', &["1", "2"], None)),
        ),
        part(
            "V",
            "V",
            "5",
            source(),
            [
                source_body(),
                sym(&[(-3, -5), (3, -5)]),
                sym(&[(0, -8), (0, -2)]),
                sym(&[(-3, 5), (3, 5)]),
            ]
            .concat(),
            Some(header()),
            Some(('V', &["1", "2"], None)),
        ),
        part(
            "I",
            "I",
            "1m",
            source(),
            [
                source_body(),
                sym(&[(0, -6), (0, 6)]),
                sym(&[(-3, 2), (0, 6), (3, 2)]),
            ]
            .concat(),
            Some(header()),
            Some(('I', &["1", "2"], None)),
        ),
        part(
            "GND",
            "#PWR",
            "0",
            vec![pin("1", "GND", 0, 0, 90, PowerIn)],
            [
                sym(&[(0, 0), (0, 8)]),
                sym(&[(-8, 8), (8, 8)]),
                sym(&[(-5, 11), (5, 11)]),
                sym(&[(-2, 14), (2, 14)]),
            ]
            .concat(),
            None,
            Some(('#', &["0"], None)),
        ),
        part(
            "VCC",
            "#PWR",
            "VCC",
            vec![pin("1", "VCC", 0, 0, 270, PowerIn)],
            [sym(&[(0, 0), (0, -10)]), sym(&[(-6, -10), (6, -10)])].concat(),
            None,
            None,
        ),
        part(
            "1N4148",
            "D",
            "1N4148",
            diode(),
            diode_body(),
            Some(chip()),
            Some((
                'D',
                &["2", "1"],
                Some(
                    ".model 1N4148 D(IS=2.52n RS=0.568 N=1.752 BV=100 IBV=100u CJO=4p M=0.4 TT=20n)",
                ),
            )),
        ),
        part(
            "LED",
            "D",
            "LED",
            diode(),
            [
                diode_body(),
                sym(&[(8, -2), (14, -8), (11, -8)]),
                sym(&[(8, 4), (14, -2), (11, -2)]),
            ]
            .concat(),
            Some(chip()),
            Some((
                'D',
                &["2", "1"],
                Some(".model LED D(IS=1e-18 RS=3 N=2 BV=5 IBV=10u CJO=20p)"),
            )),
        ),
        part(
            "2N3904",
            "Q",
            "2N3904",
            bjt(("3", "C"), ("2", "E")),
            bjt_body(&[(6, 10), (10, 10), (8, 6)]),
            Some(sot23()),
            Some((
                'Q',
                &["3", "1", "2"],
                Some(
                    ".model 2N3904 NPN(IS=6.7f BF=300 VAF=74 IKF=66m BR=0.74 RC=1 CJE=4.5p CJC=3.6p TF=300p TR=240n)",
                ),
            )),
        ),
        part(
            "2N3906",
            "Q",
            "2N3906",
            bjt(("2", "E"), ("3", "C")),
            bjt_body(&[(1, -7), (3, -5), (5, -4)]),
            Some(sot23()),
            Some((
                'Q',
                &["3", "1", "2"],
                Some(
                    ".model 2N3906 PNP(IS=1.4f BF=180 VAF=19 IKF=80m BR=4.9 RC=2.5 CJE=8p CJC=9.7p TF=180p TR=34n)",
                ),
            )),
        ),
        part(
            "NMOS",
            "M",
            "2N7002",
            vec![
                pin("1", "G", -2, 0, 180, Input),
                pin("3", "D", 1, -2, 90, Passive),
                pin("2", "S", 1, 2, 270, Passive),
            ],
            [
                sym(&[(-20, 0), (-2, 0)]),
                sym(&[(-2, -8), (-2, 8)]),
                sym(&[(1, -8), (1, 8)]),
                sym(&[(1, -6), (10, -6), (10, -20)]),
                sym(&[(1, 6), (10, 6), (10, 20)]),
                sym(&[(5, 3), (1, 6), (5, 9)]),
            ]
            .concat(),
            Some(sot23()),
            // The body terminal is tied to the source.
            Some((
                'M',
                &["3", "1", "2", "2"],
                Some(".model 2N7002 NMOS(LEVEL=1 VTO=2.1 KP=0.2 LAMBDA=0.01 CGSO=20u CGDO=5u)"),
            )),
        ),
        part(
            "OPAMP",
            "U",
            "OPAMP",
            vec![
                pin("3", "IN+", -4, -1, 180, Input),
                pin("2", "IN-", -4, 1, 180, Input),
                pin("7", "V+", 0, -4, 90, PowerIn),
                pin("4", "V-", 0, 4, 270, PowerIn),
                pin("6", "OUT", 4, 0, 0, Output),
            ],
            [
                sym(&[(-20, -25), (25, 0), (-20, 25), (-20, -25)]),
                sym(&[(-40, -10), (-20, -10)]),
                sym(&[(-40, 10), (-20, 10)]),
                sym(&[(0, -40), (0, -14)]),
                sym(&[(0, 14), (0, 40)]),
                sym(&[(25, 0), (40, 0)]),
                sym(&[(-17, -10), (-11, -10)]),
                sym(&[(-14, -13), (-14, -7)]),
                sym(&[(-17, 10), (-11, 10)]),
            ]
            .concat(),
            Some(soic8()),
            Some((
                'X',
                &["3", "2", "7", "4", "6"],
                Some(
                    ".subckt OPAMP inp inn vcc vee out\n\
                     Rin inp inn 10Meg\n\
                     B1 x 0 V=(V(vcc)+V(vee))/2+(V(vcc)-V(vee))/2*tanh(1e5*(V(inp)-V(inn)))\n\
                     Rp x y 1k\n\
                     Cp y 0 1n\n\
                     E1 z 0 y 0 1\n\
                     Ro z out 75\n\
                     .ends OPAMP",
                ),
            )),
        ),
    ]
}

/// V1 5V, R1 330, D1 and R2 1k in parallel, GND. The board is placed but not routed, 2 layers.
pub fn divider() -> Project {
    let g = |x: i64, y: i64| Pt::new(x * G, y * G);
    let lib: BTreeMap<PartId, Part> = parts()
        .into_iter()
        .filter(|p| ["V", "R", "1N4148", "GND"].contains(&p.name.as_str()))
        .map(|p| (part_id(&p.name), p))
        .collect();
    let mut sheet = Sheet {
        name: "Main".into(),
        junctions: vec![g(10, -4), g(10, 4)],
        ..Sheet::default()
    };
    let mut footprints = BTreeMap::new();
    // part, designator, value, schematic position, rotation, board position (mm), nets of pins 1 and 2
    let items = [
        ("V", "V1", "5", g(0, 0), 0, (7.0, 15.0), ["in", "0"]),
        ("R", "R1", "330", g(4, -4), 90, (17.0, 8.0), ["in", "out"]),
        (
            "1N4148",
            "D1",
            "1N4148",
            g(10, 0),
            0,
            (25.0, 15.0),
            ["0", "out"],
        ),
        ("R", "R2", "1k", g(14, 0), 0, (33.0, 15.0), ["out", "0"]),
        ("GND", "#PWR1", "0", g(0, 4), 0, (0.0, 0.0), ["0", "0"]),
    ];
    for (n, (name, designator, value, at, deg, (x, y), nets)) in (1u128..).zip(items) {
        let (id, part) = (SymbolId(n), part_id(name));
        if let Some(footprint) = lib.get(&part).and_then(|p| p.footprint.clone()) {
            let placed = Placed {
                symbol: Some(id),
                designator: designator.into(),
                footprint,
                at: Pt::mm(x, y),
                rot: Angle(0),
                back: false,
                locked: false,
                nets: ["1", "2"]
                    .into_iter()
                    .zip(nets)
                    .map(|(p, net)| (p.to_string(), NetName(net.into())))
                    .collect(),
                not_fitted: false,
                value: String::new(),
            };
            footprints.insert(FootprintId(n), placed);
        }
        let symbol = Symbol {
            unit: 0,
            part,
            designator: designator.into(),
            at,
            rot: Angle(deg * 1000),
            mirror: false,
            fields: BTreeMap::from([("value".into(), value.into())]),
            spice_override: None,
        };
        sheet.symbols.insert(id, symbol);
    }
    let end = |symbol: u128, pin: &str| {
        Some(PinRef {
            symbol: SymbolId(symbol),
            pin: pin.into(),
        })
    };
    let wires = [
        (
            vec![g(0, -2), g(0, -4), g(2, -4)],
            end(1, "1"),
            end(2, "1"),
            Some("in"),
        ),
        (
            vec![g(6, -4), g(14, -4), g(14, -2)],
            end(2, "2"),
            end(4, "1"),
            Some("out"),
        ),
        (vec![g(10, -4), g(10, -2)], None, end(3, "2"), None),
        (vec![g(0, 2), g(0, 4)], end(1, "2"), end(5, "1"), None),
        (
            vec![g(0, 4), g(14, 4), g(14, 2)],
            end(5, "1"),
            end(4, "2"),
            None,
        ),
        (vec![g(10, 4), g(10, 2)], None, end(3, "1"), None),
    ];
    for (n, (path, from, to, net)) in (1u128..).zip(wires) {
        let net_name = net.map(String::from);
        let wire = Wire {
            path,
            from,
            to,
            net_name,
        };
        sheet.wires.insert(WireId(n), wire);
    }
    let layer = |id, name: &str, kind, um: i64, epsilon_r| Layer {
        id,
        name: name.into(),
        kind,
        thickness: Nm(um * 1000),
        epsilon_r,
    };
    let board = Board {
        layers: vec![
            layer(F_SILK, "F.Silk", LayerKind::Silk, 10, None),
            layer(F_MASK, "F.Mask", LayerKind::Mask, 10, Some(3.3)),
            layer(F_CU, "F.Cu", LayerKind::Copper, 35, None),
            layer(LayerId(100), "FR4", LayerKind::Dielectric, 1510, Some(4.5)),
            layer(B_CU, "B.Cu", LayerKind::Copper, 35, None),
            layer(B_MASK, "B.Mask", LayerKind::Mask, 10, Some(3.3)),
            layer(B_SILK, "B.Silk", LayerKind::Silk, 10, None),
            layer(EDGE, "Edge.Cuts", LayerKind::Edge, 0, None),
            layer(F_COURTYARD, "F.Courtyard", LayerKind::Courtyard, 0, None),
        ],
        outline: rect(EDGE, 100_000, Pt::mm(0.0, 0.0), Pt::mm(40.0, 30.0)),
        footprints,
        ..Board::default()
    };
    let transient = Analysis::Transient {
        step: 1e-5,
        stop: 1e-3,
        start: 0.0,
    };
    Project {
        format: io::FORMAT,
        name: "divider".into(),
        root: SheetId(1),
        sheets: BTreeMap::from([(SheetId(1), sheet)]),
        board: Some(board),
        parts: lib,
        analyses: BTreeMap::from([(AnalysisId(1), transient)]),
        ..Project::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn library_is_consistent() {
        let all = parts();
        let ids: std::collections::BTreeSet<_> = all.iter().map(|p| part_id(&p.name)).collect();
        assert_eq!((all.len(), ids.len()), (13, 13));
        for p in &all {
            assert!(
                p.pins
                    .iter()
                    .all(|q| q.at.x.0 % G == 0 && q.at.y.0 % G == 0)
            );
            for n in p.spice.iter().flat_map(|s| &s.nodes).filter(|n| *n != "0") {
                assert!(p.pins.iter().any(|q| q.number == *n), "{} {n}", p.name);
            }
            if let Some(f) = &p.footprint {
                assert!(
                    p.pins
                        .iter()
                        .all(|q| f.pads.iter().any(|d| d.number == q.number))
                );
            }
        }
    }
    #[test]
    fn divider_wires_touch_pins() {
        let p = divider();
        let sheet = &p.sheets[&p.root];
        let at = |r: &PinRef| {
            let s = &sheet.symbols[&r.symbol];
            let pin = p.parts[&s.part].pins.iter().find(|q| q.number == r.pin);
            cc_geom::place(pin.unwrap().at, s.at, s.rot, s.mirror)
        };
        for w in sheet.wires.values() {
            assert!(w.from.iter().all(|r| at(r) == w.path[0]));
            assert!(w.to.iter().all(|r| Some(&at(r)) == w.path.last()));
        }
        assert_eq!(p.board.unwrap().footprints.len(), 4);
    }
}
