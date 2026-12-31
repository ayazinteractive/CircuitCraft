//! Boards as people design them, generated in code. Run with
//! `cargo test --release -p cc-route bench -- --ignored --nocapture --test-threads 1`.
use super::*;
use std::time::Instant;

const G1: LayerId = LayerId(1);
const P2: LayerId = LayerId(2);
/// (number, x, y, w, h, round hole)
type Land = (String, f64, f64, f64, f64, Option<f64>);

struct Bench {
    p: Project,
    next: u128,
}
impl Bench {
    fn new(w: f64, h: f64, cu: &[LayerId], limits: Limits) -> Self {
        let mut b = Board::default();
        for id in cu {
            b.layers.push(Layer {
                id: *id,
                name: format!("{}", id.0),
                kind: LayerKind::Copper,
                thickness: Nm(35_000),
                epsilon_r: None,
            });
        }
        b.outline.push(Drawing {
            layer: EDGE,
            width: Nm(100_000),
            kind: DrawingKind::Poly(Poly {
                outer: rect(0., 0., w, h),
                holes: vec![],
            }),
        });
        let mut p = Project {
            board: Some(b),
            ..Default::default()
        };
        let all = Rule {
            name: "all".into(),
            scope: Scope::All,
            limits,
        };
        p.rules.insert(RuleId(1), all);
        Bench { p, next: 1 }
    }
    fn class(&mut self, nets: &[&str], w: (f64, f64, f64)) {
        for n in nets {
            let r = Rule {
                name: (*n).into(),
                scope: Scope::Net(net(n)),
                limits: Limits {
                    width: Some((Nm::mm(w.0), Nm::mm(w.1), Nm::mm(w.2))),
                    ..Default::default()
                },
            };
            let id = RuleId(self.p.rules.len() as u128 + 1);
            self.p.rules.insert(id, r);
        }
    }
    /// `nets` in the order of the lands; "" leaves the pad open.
    fn put(&mut self, lands: &[Land], at: (f64, f64), rot: i32, nets: &[&str]) {
        assert_eq!(lands.len(), nets.len());
        let pads = lands.iter().map(|(n, x, y, w, h, hole)| Pad {
            margin: Default::default(),
            number: n.clone(),
            at: Pt::mm(*x, *y),
            rot: Angle(0),
            size: Pt::mm(*w, *h),
            shape: if w == h {
                PadShape::Round
            } else {
                PadShape::Rect
            },
            drill: hole.map(|d| Drill {
                size: Pt::mm(d, d),
                plated: true,
            }),
            layers: if hole.is_some() {
                vec![F_CU, B_CU]
            } else {
                vec![F_CU]
            },
        });
        let own = lands.iter().zip(nets).filter(|x| !x.1.is_empty());
        let placed = Placed {
            symbol: None,
            designator: format!("X{}", self.next),
            footprint: Footprint {
                pads: pads.collect(),
                ..Default::default()
            },
            at: Pt::mm(at.0, at.1),
            rot: Angle(rot * 1000),
            back: false,
            locked: false,
            nets: own.map(|(l, n)| (l.0.clone(), net(n))).collect(),
            not_fitted: false,
            value: String::new(),
        };
        let b = self.p.board.as_mut().unwrap();
        b.footprints.insert(FootprintId(self.next), placed);
        self.next += 1;
    }
    /// 0603 part; pad 1 is on the left at 0 degrees, at the bottom at 90.
    fn chip(&mut self, at: (f64, f64), rot: i32, a: &str, b: &str) {
        let l = |n: &str, x| (n.to_string(), x, 0., 0.8, 0.95, None);
        self.put(&[l("1", -0.775), l("2", 0.775)], at, rot, &[a, b]);
    }
    /// 0402 part.
    fn tiny(&mut self, at: (f64, f64), rot: i32, a: &str, b: &str) {
        let l = |n: &str, x| (n.to_string(), x, 0., 0.56, 0.62, None);
        self.put(&[l("1", -0.48), l("2", 0.48)], at, rot, &[a, b]);
    }
    /// Pin header, numbered row by row.
    fn header(&mut self, at: (f64, f64), cols: usize, nets: &[&str]) {
        let lands: Vec<Land> = (0..nets.len())
            .map(|i| {
                let (x, y) = ((i % cols) as f64 * 2.54, (i / cols) as f64 * 2.54);
                (format!("{}", i + 1), x, y, 1.7, 1.7, Some(1.0))
            })
            .collect();
        self.put(&lands, at, 0, nets);
    }
    /// Two rows of `nets.len() / 2` pins, numbered like an IC.
    #[allow(clippy::too_many_arguments)]
    fn dual(
        &mut self,
        at: (f64, f64),
        rot: i32,
        pitch: f64,
        x: f64,
        pad: (f64, f64),
        hole: Option<f64>,
        nets: &[&str],
    ) {
        let half = nets.len() / 2;
        let top = (half - 1) as f64 * pitch / 2.;
        let lands: Vec<Land> = (0..nets.len())
            .map(|i| {
                let (x, y) = if i < half {
                    (-x, i as f64 * pitch - top)
                } else {
                    (x, top - (i - half) as f64 * pitch)
                };
                (format!("{}", i + 1), x, y, pad.0, pad.1, hole)
            })
            .collect();
        self.put(&lands, at, rot, nets);
    }
    fn zone(&mut self, n: &str, layer: LayerId) {
        let b = self.p.board.as_ref().unwrap();
        let DrawingKind::Poly(o) = &b.outline[0].kind else {
            return;
        };
        let (w, h) = (o.outer[2].x.to_mm(), o.outer[2].y.to_mm());
        let outline = rect(0.3, 0.3, w - 0.6, h - 0.6);
        let drc = Drc::new(&self.p);
        let cut: Vec<Poly> = (board_shapes(b, &[F_CU, G1, P2, B_CU]).iter())
            .filter(|s| s.pad && s.net != Some(net(n)))
            .filter(|s| {
                s.layers.contains(
                    &[F_CU, G1, P2, B_CU]
                        .iter()
                        .position(|l| *l == layer)
                        .unwrap(),
                )
            })
            .filter_map(|s| {
                let (lo, hi) = bounds(s)?;
                let r = s.r + drc.need(Some(&net(n)), s.net.as_ref(), lo).0 as f64 + 10_000.;
                let r = Nm(r as i64);
                let outer = vec![
                    Pt {
                        x: lo.x - r,
                        y: lo.y - r,
                    },
                    Pt {
                        x: hi.x + r,
                        y: lo.y - r,
                    },
                    Pt {
                        x: hi.x + r,
                        y: hi.y + r,
                    },
                    Pt {
                        x: lo.x - r,
                        y: hi.y + r,
                    },
                ];
                Some(Poly {
                    outer,
                    holes: vec![],
                })
            })
            .collect();
        let all = [Poly {
            outer: outline.clone(),
            holes: vec![],
        }];
        let zone = Zone {
            net: Some(net(n)),
            layers: vec![layer],
            outline,
            priority: 0,
            keepout: false,
            fill: [(layer, ops::difference(&all, &cut))].into(),
            filled_at: Some(1),
        };
        let b = self.p.board.as_mut().unwrap();
        b.zones.insert(ZoneId(b.zones.len() as u128 + 1), zone);
    }
}
fn net(s: &str) -> NetName {
    NetName(s.into())
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<Pt> {
    [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
        .map(|(x, y)| Pt::mm(x, y))
        .to_vec()
}

/// LQFP-64 board with USB, regulator, crystal, two 20-pin headers, SWD and 46 passives. Default design rules.
pub fn mcu(cu: &[LayerId]) -> Project {
    let mut b = Bench::new(66., 56., cu, Limits::default());
    b.class(&["3V3", "GND"], (0.2, 0.4, 3.));
    b.class(&["5V", "VBUS"], (0.2, 0.6, 3.));
    let io: Vec<String> = (0..40).map(|i| format!("IO{i}")).collect();
    let io = |i: usize| io[i].as_str();
    // Left side downwards, bottom to the right, right side upwards, top to the left.
    let mut pins = [
        "3V3", "LED1", "LED2", "KEY", "XI", "XO", "NRST", "", "", "", "", "GND", "VDDA", "", "", "",
    ];
    for (k, p) in pins.iter_mut().filter(|p| p.is_empty()).enumerate() {
        *p = io(k);
    }
    let mut nets: Vec<&str> = pins.to_vec();
    nets.extend([
        io(7),
        "GND",
        "3V3",
        io(8),
        io(9),
        io(10),
        io(11),
        io(12),
        io(13),
        io(14),
        io(15),
        io(16),
        io(17),
        io(18),
        "GND",
        "3V3",
    ]);
    nets.extend([
        io(19),
        io(20),
        io(21),
        io(22),
        io(23),
        io(24),
        io(25),
        io(26),
        "TX",
        "RX",
        io(27),
        "DM",
        "DP",
        "SWDIO",
        "GND",
        "3V3",
    ]);
    nets.extend([
        "SWCLK",
        io(28),
        io(29),
        io(30),
        io(31),
        io(32),
        io(33),
        io(34),
        "SCL",
        "SDA",
        io(35),
        "BOOT0",
        "LED3",
        "PWM",
        "GND",
        "3V3",
    ]);
    let at = (33., 26.);
    let lands: Vec<Land> = (0..64)
        .map(|i| {
            let t = (i % 16) as f64 * 0.5 - 3.75;
            let (x, y) = [(-5.7, t), (t, 5.7), (5.7, -t), (-t, -5.7)][i / 16];
            let (w, h) = if (i / 16) % 2 == 0 {
                (1.5, 0.3)
            } else {
                (0.3, 1.5)
            };
            (format!("{}", i + 1), x, y, w, h, None)
        })
        .collect();
    b.put(&lands, at, 0, &nets);
    // Headers: roughly the order around the chip, with a few signals out of place.
    let left = [
        "3V3",
        "GND",
        io(28),
        io(29),
        io(30),
        io(31),
        io(0),
        io(1),
        io(2),
        io(3),
        io(5),
        io(4),
        io(6),
        io(7),
        io(8),
        io(9),
        io(10),
        "NRST",
        "5V",
        "GND",
    ];
    let right = [
        "3V3",
        "GND",
        "SCL",
        "SDA",
        io(34),
        io(33),
        io(32),
        io(35),
        "PWM",
        io(27),
        io(26),
        io(25),
        io(23),
        io(24),
        io(22),
        io(21),
        io(20),
        io(19),
        "5V",
        "GND",
    ];
    b.header((3., 4.), 1, &left);
    b.header((63., 4.), 1, &right);
    b.header((22., 3.), 1, &["3V3"]);
    b.header((26., 3.), 5, &["3V3", "SWDIO", "SWCLK", "NRST", "GND"]);
    b.header((44., 3.), 4, &["TX", "RX", "3V3", "GND"]);
    b.header(
        (13., 52.),
        8,
        &[
            io(11),
            io(12),
            io(13),
            io(14),
            io(15),
            io(16),
            io(17),
            io(18),
        ],
    );
    // Micro USB at the bottom edge with its series resistors.
    let mut usb: Vec<Land> = (0..5)
        .map(|i| {
            (
                format!("{}", i + 1),
                i as f64 * 0.65 - 1.3,
                -2.7,
                0.4,
                1.35,
                None,
            )
        })
        .collect();
    usb.push(("6".into(), -3.5, 0., 1.8, 1.8, Some(1.1)));
    usb.push(("7".into(), 3.5, 0., 1.8, 1.8, Some(1.1)));
    b.put(
        &usb,
        (44., 53.),
        0,
        &["VBUS", "UDM", "UDP", "", "GND", "GND", "GND"],
    );
    b.tiny((43.2, 46.), 90, "UDM", "DM");
    b.tiny((45.2, 46.), 90, "UDP", "DP");
    // SOT-223 regulator, fuse and its capacitors.
    let sot: Vec<Land> = [
        ("1", -2.3, 3.15, 1.5, 2.),
        ("2", 0., 3.15, 1.5, 2.),
        ("3", 2.3, 3.15, 1.5, 2.),
        ("4", 0., -3.15, 3.8, 2.),
    ]
    .map(|(n, x, y, w, h)| (n.to_string(), x, y, w, h, None))
    .to_vec();
    b.put(&sot, (54.5, 42.), 0, &["GND", "3V3", "5V", "3V3"]);
    b.chip((50.5, 49.5), 0, "VBUS", "5V");
    b.chip((55.5, 49.5), 0, "5V", "GND");
    b.chip((49., 39.), 90, "GND", "3V3");
    b.chip((49., 43.), 90, "GND", "3V3");
    // Crystal with load capacitors.
    let xtal: Vec<Land> = [
        ("1", -1.1, 0.85),
        ("2", 1.1, 0.85),
        ("3", 1.1, -0.85),
        ("4", -1.1, -0.85),
    ]
    .map(|(n, x, y)| (n.to_string(), x, y, 1.4, 1.2, None))
    .to_vec();
    b.put(&xtal, (20., 25.), 0, &["XO", "GND", "XI", "GND"]);
    b.tiny((19.6, 22.6), 0, "GND", "XI");
    b.tiny((19.6, 27.4), 0, "GND", "XO");
    // Decoupling next to the supply pins.
    b.tiny((24.6, 21.), 90, "GND", "3V3");
    b.tiny((23., 30.), 0, "GND", "VDDA");
    b.chip((19.5, 30.), 0, "GND", "VDDA");
    b.chip((19.5, 32.), 0, "3V3", "VDDA");
    b.tiny((30.5, 34.6), 0, "GND", "3V3");
    b.tiny((38., 34.), 0, "3V3", "GND");
    b.tiny((41.2, 21.), 90, "GND", "3V3");
    b.tiny((28., 17.6), 0, "3V3", "GND");
    b.chip((42.5, 36.5), 0, "3V3", "GND");
    b.chip((23.5, 36.5), 0, "GND", "3V3");
    // Reset, boot, key, pull-ups, LEDs.
    b.chip((13., 29.), 0, "NRST", "3V3");
    b.chip((13., 31.), 0, "NRST", "GND");
    b.chip((33., 14.), 90, "BOOT0", "GND");
    b.chip((43., 11.), 90, "SCL", "3V3");
    b.chip((45., 11.), 90, "SDA", "3V3");
    b.chip((13., 17.), 0, "KEY", "3V3");
    b.chip((13., 19.), 0, "KEY", "GND");
    for (i, led) in ["LED1", "LED2", "LED3"].into_iter().enumerate() {
        let a = format!("A{led}");
        let x = 11. + 4. * i as f64;
        b.chip((x, 11.), 90, led, &a);
        b.chip((x, 7.), 90, &a, "GND");
    }
    // Filters on analog inputs and more passives, 46 in all.
    for (i, n) in [0, 1, 2, 3].into_iter().enumerate() {
        b.tiny((10., 21.5 + 1.3 * i as f64), 0, "GND", io(n));
    }
    for (i, n) in [22, 21, 20, 19].into_iter().enumerate() {
        b.tiny((55., 31. + 1.3 * i as f64), 0, "GND", io(n));
    }
    for (i, n) in [11, 13, 15, 17].into_iter().enumerate() {
        b.tiny((15. + 5.08 * i as f64, 48.), 90, io(n), "GND");
    }
    b.chip((38.5, 11.), 90, "SWDIO", "3V3");
    b.chip((36.5, 11.), 90, "SWCLK", "GND");
    b.chip((50., 20.), 90, "PWM", "GND");
    if cu.len() > 2 {
        b.zone("GND", G1);
        b.zone("3V3", P2);
    } else {
        b.zone("GND", B_CU);
    }
    b.p
}
/// 0.8 mm BGA-100 with 60 signals to three headers, on four layers with GND and 1V8 planes.
pub fn bga() -> Project {
    let limits = Limits {
        clearance: Some(Nm::mm(0.1)),
        width: Some((Nm::mm(0.1), Nm::mm(0.127), Nm::mm(3.))),
        via: Some((Nm::mm(0.45), Nm::mm(0.2))),
        annular: Some(Nm::mm(0.1)),
        ..Default::default()
    };
    let mut b = Bench::new(56., 50., &[F_CU, G1, P2, B_CU], limits);
    b.class(&["GND", "1V8"], (0.1, 0.25, 3.));
    let sig: Vec<String> = (0..60).map(|i| format!("S{i}")).collect();
    let center = |v: usize| v as f64 - 4.5;
    // Supply in the middle 4 x 4 and in the corners; the outer balls are signals in the order of their angle.
    let mut balls: Vec<(usize, usize)> = (0..100).map(|i| (i % 10, i / 10)).collect();
    let supply = |&(x, y): &(usize, usize)| (3..7).contains(&x) && (3..7).contains(&y);
    let edge = |&(x, y): &(usize, usize)| x.min(9 - x).min(y.min(9 - y)) as i64;
    balls.retain(|p| !supply(p));
    let angle = |&(x, y): &(usize, usize)| (center(y).atan2(center(x)) * 1e6) as i64;
    balls.sort_by_key(|p| (angle(p), edge(p)));
    let mut name = vec![String::new(); 100];
    let mut k = 0;
    for (i, (x, y)) in balls.iter().enumerate() {
        name[y * 10 + x] = if i % 7 == 3 {
            if i % 2 == 0 { "GND" } else { "1V8" }.into()
        } else if k < 60 {
            k += 1;
            sig[k - 1].clone()
        } else {
            String::new()
        };
    }
    for (i, name) in name.iter_mut().enumerate() {
        if supply(&(i % 10, i / 10)) {
            *name = if (i + i / 10) % 2 == 0 { "GND" } else { "1V8" }.into();
        }
    }
    let lands: Vec<Land> = (0..100)
        .map(|i| {
            (
                format!("{}", i + 1),
                center(i % 10) * 0.8,
                center(i / 10) * 0.8,
                0.4,
                0.4,
                None,
            )
        })
        .collect();
    let nets: Vec<&str> = name.iter().map(String::as_str).collect();
    b.put(&lands, (28., 25.), 0, &nets);
    // Angles start at the left and go over the top: left upper half, top, right, bottom, left lower half.
    let s = |i: usize| sig[i].as_str();
    let mut row = |at, cols, from: usize, to: usize, back: bool| {
        let mut n: Vec<&str> = (from..to).map(s).collect();
        if back {
            n.reverse();
        }
        n.extend(["GND", "1V8"]);
        b.header(at, cols, &n);
    };
    row((3., 6.), 1, 0, 8, true);
    row((8., 3.), 16, 8, 22, false);
    row((52., 6.), 1, 22, 36, false);
    row((8., 47.), 16, 36, 50, true);
    row((8., 22.), 1, 50, 60 - 2, true);
    for i in 0..8 {
        let y = 16. + 2.5 * i as f64;
        b.tiny((20., y), 0, "GND", "1V8");
        b.tiny((36.5, y), 0, "1V8", "GND");
    }
    b.zone("GND", G1);
    b.zone("1V8", P2);
    b.p
}
/// DIP logic, transistors in TO-220, axial resistors, radial capacitors, terminal blocks: all through-hole.
pub fn through_hole() -> Project {
    let mut b = Bench::new(100., 80., &[F_CU, B_CU], Limits::default());
    b.class(&["VCC", "GND"], (0.25, 0.6, 3.));
    b.class(&["12V", "O0", "O1", "O2", "O3"], (0.25, 1., 4.));
    let d: Vec<String> = (0..16).map(|i| format!("D{i}")).collect();
    let d = |i: usize| d[i].as_str();
    let dip =
        |b: &mut Bench, at, x, nets: &[&str]| b.dual(at, 0, 2.54, x, (1.6, 1.6), Some(0.8), nets);
    dip(
        &mut b,
        (30., 28.),
        3.81,
        &[
            "RST",
            "RXD",
            "TXD",
            d(0),
            d(1),
            d(2),
            d(3),
            "VCC",
            "GND",
            "XA",
            "XB",
            d(4),
            d(5),
            d(6),
            d(7),
            d(8),
            d(9),
            "MOSI",
            "MISO",
            "SCK",
            "VCC",
            "VCC",
            "GND",
            "A0",
            "A1",
            "A2",
            "SDA",
            "SCL",
        ],
    );
    dip(
        &mut b,
        (52., 18.),
        3.81,
        &[
            "Q1",
            "Q2",
            "Q3",
            "Q4",
            "Q5",
            "Q6",
            "Q7",
            "GND",
            "",
            "VCC",
            "SCK",
            d(8),
            "GND",
            "MOSI",
            "Q0",
            "VCC",
        ],
    );
    dip(
        &mut b,
        (52., 44.),
        3.81,
        &[
            d(0),
            d(1),
            "N1",
            d(2),
            d(3),
            "N2",
            "GND",
            "N3",
            d(4),
            d(5),
            "N0",
            d(6),
            d(7),
            "VCC",
        ],
    );
    let axial = |b: &mut Bench, x: f64, y: f64, rot, n: &str, m: &str| {
        let l = |s: &str, x| (s.to_string(), x, 0., 1.6, 1.6, Some(0.8));
        b.put(&[l("1", -5.08), l("2", 5.08)], (x, y), rot, &[n, m]);
    };
    for i in 0..8 {
        let (q, l) = (format!("Q{i}"), format!("L{i}"));
        axial(&mut b, 68., 8. + 3. * i as f64, 0, &q, &l);
        let lands: Vec<Land> = [("1", -1.27), ("2", 1.27)]
            .map(|(n, x)| (n.to_string(), x, 0., 1.8, 1.8, Some(0.9)))
            .to_vec();
        b.put(
            &lands,
            (80. + 6. * (i % 2) as f64, 8. + 3. * i as f64),
            0,
            &[&l, "GND"],
        );
    }
    for i in 0..4 {
        let (n, g, o) = (format!("N{i}"), format!("G{i}"), format!("O{i}"));
        axial(&mut b, 68., 36. + 7. * i as f64, 0, &n, &g);
        axial(&mut b, 68., 39. + 7. * i as f64, 0, &g, "GND");
        let to: Vec<Land> = (0..3)
            .map(|k| {
                (
                    format!("{}", k + 1),
                    0.,
                    2.54 * k as f64 - 2.54,
                    2.,
                    1.7,
                    Some(1.1),
                )
            })
            .collect();
        b.put(&to, (82., 38. + 8. * i as f64), 0, &[&g, &o, "GND"]);
        let block: Vec<Land> = [("1", -2.54), ("2", 2.54)]
            .map(|(n, y)| (n.to_string(), 0., y, 3., 3., Some(1.5)))
            .to_vec();
        b.put(&block, (94., 38. + 10.2 * i as f64), 0, &["12V", &o]);
    }
    b.header((5., 6.), 1, &["RXD", "TXD", "VCC", "GND", "RST"]);
    b.header(
        (5., 24.),
        1,
        &["A0", "A1", "A2", "SDA", "SCL", "VCC", "GND"],
    );
    b.header((5., 46.), 2, &["MISO", "VCC", "SCK", "MOSI", "RST", "GND"]);
    for (i, n) in ["A0", "A1", "A2"].into_iter().enumerate() {
        axial(&mut b, 14., 60. + 4. * i as f64, 0, n, "GND");
    }
    for (i, n) in ["SDA", "SCL", "RST"].into_iter().enumerate() {
        axial(&mut b, 32., 60. + 4. * i as f64, 0, n, "VCC");
    }
    axial(&mut b, 14., 14., 90, "XA", "GND");
    axial(&mut b, 18., 14., 90, "XB", "GND");
    let two = |b: &mut Bench, x, y, n: &str, m: &str| {
        let l = |s: &str, x| (s.to_string(), x, 0., 1.8, 1.8, Some(0.9));
        b.put(&[l("1", -2.44), l("2", 2.44)], (x, y), 0, &[n, m]);
    };
    two(&mut b, 17., 36., "XA", "XB");
    two(&mut b, 42., 68., "VCC", "GND");
    two(&mut b, 52., 68., "12V", "GND");
    two(&mut b, 52., 32., "VCC", "GND");
    two(&mut b, 30., 50., "VCC", "GND");
    b.p
}
/// Four SO-14 quad op-amps as 16 filter stages, 80 0603 parts, two supplies and ground, no pour.
pub fn opamps() -> Project {
    let mut b = Bench::new(66., 46., &[F_CU, B_CU], Limits::default());
    b.class(&["VCC", "VEE", "GND"], (0.2, 0.4, 3.));
    let n = |k: &str, i: usize| format!("{k}{i}");
    for chip in 0..4 {
        let s = |k: &str, i: usize| n(k, chip * 4 + i);
        let (cx, cy) = (17. + 32. * (chip % 2) as f64, 13. + 20. * (chip / 2) as f64);
        let nets = [
            s("OUT", 0),
            s("INN", 0),
            s("INP", 0),
            "VCC".into(),
            s("INP", 1),
            s("INN", 1),
            s("OUT", 1),
            s("OUT", 2),
            s("INN", 2),
            s("INP", 2),
            "VEE".into(),
            s("INP", 3),
            s("INN", 3),
            s("OUT", 3),
        ];
        let nets: Vec<&str> = nets.iter().map(String::as_str).collect();
        b.dual((cx, cy), 0, 1.27, 2.7, (1.55, 0.6), None, &nets);
        b.chip((cx, cy - 6.), 0, "VCC", "GND");
        b.chip((cx, cy + 6.), 0, "GND", "VEE");
        for i in 0..4 {
            let side = if i < 2 { -1. } else { 1. };
            let up = if i == 0 || i == 3 { -1. } else { 1. };
            let (x, y) = (cx + side * 6., cy + up * 4.);
            let stage = chip * 4 + i;
            let input = if stage == 0 {
                "IN".to_string()
            } else {
                n("OUT", stage - 1)
            };
            // Feedback R and C, input R, bias R and its capacitor.
            b.chip((x, y - 1.6), 0, &s("INN", i), &s("OUT", i));
            b.chip((x, y), 0, &s("INN", i), &s("OUT", i));
            b.chip((x, y + 1.6), 0, &input, &s("INN", i));
            b.chip((x + side * 3.6, y), 0, &s("INP", i), "GND");
            b.chip((x + side * 3.6, y + 1.6), 0, &s("INP", i), "GND");
        }
    }
    b.header((2.5, 13.), 1, &["VCC", "GND", "VEE"]);
    b.header((2.5, 30.), 1, &["IN", "GND", "OUT3", "OUT7"]);
    b.header((63.5, 15.), 1, &["OUT11", "GND", "OUT15"]);
    b.p
}

/// Length of the shortest tree over the pads of the nets without a pour.
fn spanning(p: &Project, routed: &dyn Fn(&NetName) -> bool) -> f64 {
    let mut pins: BTreeMap<NetName, Vec<Pt>> = BTreeMap::new();
    for f in p.board.as_ref().unwrap().footprints.values() {
        for pad in &f.footprint.pads {
            if let Some(n) = f.nets.get(&pad.number).filter(|n| routed(n)) {
                let at = place(pad.at, f.at, f.rot, f.back);
                pins.entry(n.clone()).or_default().push(at);
            }
        }
    }
    let mut sum = 0.;
    for mut pts in pins.into_values() {
        let mut tree = vec![pts.remove(0)];
        while !pts.is_empty() {
            let far = |q: &Pt| tree.iter().map(|t| dist(*t, *q)).fold(f64::MAX, f64::min);
            let (i, d) = (pts.iter().map(far).enumerate())
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            sum += d;
            tree.push(pts.remove(i));
        }
    }
    sum / 1e6
}
/// Tracks that do not run at a multiple of 45 degrees.
fn askew(r: &RouteResult) -> usize {
    let bad = |t: &&Track| match t.seg {
        Seg::Line { a, b } => {
            let (dx, dy) = ((b.x - a.x).0.abs(), (b.y - a.y).0.abs());
            dx != 0 && dy != 0 && dx != dy
        }
        Seg::Arc { .. } => true,
    };
    r.tracks.iter().filter(bad).count()
}
/// Corners between two tracks, and places where two tracks of a net meet at less than 90 degrees, both outside
/// pads and vias.
fn corners(p: &Project, r: &RouteResult) -> (usize, usize) {
    let b = p.board.as_ref().unwrap();
    let cu: Vec<LayerId> = b.layers.iter().map(|l| l.id).collect();
    let pads: Vec<Shape> = board_shapes(b, &cu).into_iter().filter(|s| s.pad).collect();
    let mut at: BTreeMap<(LayerId, Pt), Vec<(i64, i64)>> = BTreeMap::new();
    for t in &r.tracks {
        let e = flatten(&t.seg);
        for (a, b) in [(e[0], e[1]), (e[1], e[0])] {
            let way = ((b.x - a.x).0, (b.y - a.y).0);
            at.entry((t.layer, a)).or_default().push(way);
        }
    }
    at.retain(|(l, p), _| {
        !r.vias.iter().any(|v| v.at == *p)
            && !pads
                .iter()
                .any(|s| s.layers.iter().any(|i| cu[*i] == *l) && s.dist_seg(*p, *p) == 0.)
    });
    let dot = |a: &(i64, i64), b: &(i64, i64)| {
        i128::from(a.0) * i128::from(b.0) + i128::from(a.1) * i128::from(b.1)
    };
    let turn = |v: &&Vec<(i64, i64)>| {
        v.len() == 2 && {
            let c =
                i128::from(v[0].0) * i128::from(v[1].1) - i128::from(v[0].1) * i128::from(v[1].0);
            c != 0
        }
    };
    let sharp = |v: &&Vec<(i64, i64)>| (0..v.len()).any(|i| (0..i).any(|j| dot(&v[i], &v[j]) > 0));
    (
        at.values().filter(turn).count(),
        at.values().filter(sharp).count(),
    )
}
struct Score {
    failed: usize,
    /// Track length over the spanning tree length, for the routed nets without a pour.
    ratio: f64,
    new: Vec<Finding>,
}
fn measure(name: &str, p: &Project) -> Score {
    let start = Instant::now();
    let r = tests::run(p);
    let time = start.elapsed();
    let (_, new) = tests::apply(p, &r);
    let mut count: BTreeMap<&NetName, usize> = BTreeMap::new();
    let b = p.board.as_ref().unwrap();
    let nets = b.footprints.values().flat_map(|f| f.nets.values());
    nets.for_each(|n| *count.entry(n).or_default() += 1);
    let total = count.values().filter(|c| **c > 1).count();
    let failed: BTreeSet<&NetName> = r.failed.iter().map(|f| &f.0).collect();
    let poured = |n: &NetName| b.zones.values().any(|z| z.net.as_ref() == Some(n));
    let ours = |n: &NetName| !poured(n) && !failed.contains(n);
    let len = |all: bool| -> f64 {
        let own = r
            .tracks
            .iter()
            .filter(|t| all || t.net.as_ref().is_some_and(ours));
        own.map(|t| {
            flatten(&t.seg)
                .windows(2)
                .map(|w| dist(w[0], w[1]))
                .sum::<f64>()
        })
        .sum::<f64>()
            / 1e6
    };
    let bound = spanning(p, &ours);
    let ratio = len(false) / bound;
    println!(
        "{name:<14} {}/{total} nets, {} vias, {} tracks, {:.0} mm ({:.0} on nets without a pour, MST {bound:.0}, ratio {ratio:.3}), {time:.2?}, {} new findings, {} askew, {:?} (corners, acute)",
        total - failed.len(),
        r.vias.len(),
        r.tracks.len(),
        len(true),
        len(false),
        new.len(),
        askew(&r),
        corners(p, &r)
    );
    for o in r.open.iter().take(6) {
        println!("    {} {}: {}", o.net.0, o.pin, o.why);
    }
    for m in &r.messages {
        println!("    {m}");
    }
    for f in r.failed.iter().take(12) {
        println!("    {}: {}", f.0.0, f.1);
    }
    Score {
        failed: failed.len(),
        ratio,
        new,
    }
}
fn boards() -> [(&'static str, Project); 5] {
    [
        ("mcu 2 layers", mcu(&[F_CU, B_CU])),
        ("mcu 4 layers", mcu(&[F_CU, G1, P2, B_CU])),
        ("bga 4 layers", bga()),
        ("through-hole", through_hole()),
        ("op-amps", opamps()),
    ]
}
#[test]
fn a_narrow_track_leaves_a_fine_pitch_pad_and_widens_again() {
    let mut b = Bench::new(20., 10., &[F_CU, B_CU], Limits::default());
    b.class(&["P"], (0.2, 0.5, 3.));
    let row = |n: usize| -> Vec<Land> {
        let at = |i: usize| (format!("{i}"), 0., i as f64 * 0.5, 1.5, 0.3, None);
        (0..n).map(at).collect()
    };
    b.put(&row(5), (4., 4.), 0, &["A", "B", "P", "C", "D"]);
    b.chip((15., 5.), 0, "P", "");
    let r = tests::run(&b.p);
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    assert_eq!(tests::apply(&b.p, &r).1, vec![]);
    let (mut wide, mut narrow) = (0., 0.);
    for t in &r.tracks {
        let Seg::Line { a, b } = t.seg else { continue };
        if t.width == Nm::mm(0.5) {
            wide += dist(a, b) / 1e6;
        } else {
            assert_eq!(t.width, Nm::mm(0.2));
            assert!(a.x.max(b.x) < Nm::mm(6.));
            narrow += dist(a, b) / 1e6;
        }
    }
    assert!(wide > 7. && narrow > 0. && narrow < 2., "{wide} {narrow}");
}
#[test]
fn surface_pads_reach_a_plane_through_a_via_beside_them() {
    let mut b = Bench::new(40., 10., &[F_CU, G1, P2, B_CU], Limits::default());
    b.chip((4., 5.), 0, "GND", "");
    b.chip((36., 5.), 0, "GND", "");
    b.zone("GND", G1);
    let r = tests::run(&b.p);
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    assert_eq!((r.vias.len(), tests::apply(&b.p, &r).1), (2, vec![]));
    let pads = board_shapes(b.p.board.as_ref().unwrap(), &[F_CU]);
    for v in &r.vias {
        let gap = pads
            .iter()
            .filter(|s| s.pad)
            .map(|s| s.dist_seg(v.at, v.at));
        assert!(gap.fold(f64::MAX, f64::min) >= v.size.0 as f64 / 2.);
    }
    let len = |t: &Track| {
        flatten(&t.seg)
            .windows(2)
            .map(|w| dist(w[0], w[1]))
            .sum::<f64>()
    };
    assert!(
        r.tracks.iter().map(len).sum::<f64>() < 3e6,
        "{:?}",
        r.tracks
    );
}
/// Two bars of copper on both layers, one above the other, `gap` mm apart around y = 5 mm.
fn channel(gap: f64) -> Bench {
    let mut b = Bench::new(20., 10., &[F_CU], Limits::default());
    let h = 5. - gap / 2.;
    let bar = |y| [("1".to_string(), 0., 0., 6., h, None::<f64>)].map(|l| (l, (10., y)));
    for (l, at) in [bar(h / 2.), bar(10. - h / 2.)].concat() {
        b.put(&[l], at, 0, &[""]);
    }
    b
}
#[test]
fn a_track_runs_in_the_middle_of_a_gap() {
    let mut b = channel(1.1);
    // The straight line between the pads would pass close to the upper bar.
    b.chip((2., 4.8), 0, "", "A");
    b.chip((18., 4.8), 0, "A", "");
    let r = tests::run(&b.p);
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    for t in &r.tracks {
        let e = flatten(&t.seg);
        let (x0, x1) = (e[0].x.min(e[1].x).to_mm(), e[0].x.max(e[1].x).to_mm());
        if x0 < 13. && x1 > 7. {
            assert!((e[0].y.to_mm() - 5.).abs() < 0.11, "{t:?}");
        }
    }
}
#[test]
fn a_net_without_room_names_the_net_in_its_way() {
    let mut b = channel(0.8);
    b.chip((2., 3.), 0, "", "A");
    b.chip((18., 3.), 0, "A", "");
    b.chip((2., 7.), 0, "", "B");
    b.chip((18., 7.), 0, "B", "");
    let r = tests::run(&b.p);
    let other = if r.failed[0].0 == net("A") { "B" } else { "A" };
    assert_eq!((r.failed.len(), r.tracks.is_empty()), (1, false));
    assert!(
        r.failed[0]
            .1
            .ends_with(&format!("crosses the tracks of {other}")),
        "{:?}",
        r.failed
    );
}
#[test]
fn rivals_find_their_ways_and_the_result_repeats() {
    let p = tests::dense();
    let mut last = 0.0;
    let mut steps = 0;
    let mut progress = |v: f32| {
        assert!((last..=1.0).contains(&v), "{last} {v}");
        steps += i32::from(v > last);
        last = v;
    };
    let q = RouteRequest::default();
    let a = autoroute(&p, &q, &mut progress, &Cancel::default());
    let b = autoroute(&p, &q, &mut |_| {}, &Cancel::default());
    assert_eq!(
        (&a.tracks, &a.vias, &a.failed),
        (&b.tracks, &b.vias, &b.failed)
    );
    assert_eq!(askew(&a), 0);
    assert!(last == 1.0 && steps > 20, "{last} {steps}");
}
#[test]
fn the_boards_are_clean_before_routing() {
    for (name, p) in boards() {
        let bad = Drc::new(&p).check(&Cancel::default());
        assert!(bad.is_empty(), "{name}: {bad:#?}");
    }
}
/// Four of the 4-layer boards on one panel-sized board: 249 nets.
fn large() -> Project {
    let mut p = mcu(&[F_CU, G1, P2, B_CU]);
    let b = p.board.as_mut().unwrap();
    let one = std::mem::take(&mut b.footprints);
    b.outline[0].kind = DrawingKind::Poly(Poly {
        outer: rect(0., 0., 132., 112.),
        holes: vec![],
    });
    let mut zones = std::mem::take(&mut b.zones);
    for k in 0..4u128 {
        let by = Pt::mm(66. * (k % 2) as f64, 56. * (k / 2) as f64);
        for (id, f) in &one {
            let mut f = f.clone();
            f.at = f.at + by;
            for n in f
                .nets
                .values_mut()
                .filter(|n| !["GND", "3V3"].contains(&n.0.as_str()))
            {
                n.0 = format!("{}_{k}", n.0);
            }
            b.footprints.insert(FootprintId(id.0 + 1000 * k), f);
        }
    }
    for z in zones.values_mut() {
        let Some(n) = z.net.clone() else { continue };
        let mut bench = Bench {
            p: std::mem::take(&mut p),
            next: 1,
        };
        bench.zone(&n.0, z.layers[0]);
        p = bench.p;
    }
    p
}
#[test]
#[ignore = "slow without --release"]
fn bench_large() {
    assert_eq!(measure("large", &large()).new, vec![]);
    assert_eq!(measure("dense", &tests::dense()).new, vec![]);
    assert_eq!(measure("usb pairs", &usb(0.2, None)).new, vec![]);
    assert_eq!(measure("bga 0.5 mm", &hopeless()).new, vec![]);
}
#[test]
#[ignore = "slow without --release"]
fn cancel_is_quick() {
    let mut worst = 0.0f64;
    let boards = [mcu(&[F_CU, B_CU]), hopeless(), usb(0.2, None)];
    let times = [1, 20, 50, 100, 200, 400, 600, 800, 1000, 1200, 1500];
    for (p, ms) in boards.iter().flat_map(|p| times.map(|ms| (p, ms))) {
        let c = Cancel::default();
        let (d, start) = (c.clone(), Instant::now());
        let timer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            d.cancel();
            Instant::now()
        });
        let r = autoroute(p, &RouteRequest::default(), &mut |_| {}, &c);
        let end = Instant::now();
        let at = timer.join().unwrap();
        if end > at {
            assert!(r.tracks.is_empty() && !r.failed.is_empty());
            worst = worst.max((end - at).as_secs_f64() * 1e3);
        }
        println!("cancel at {ms} ms, whole run {:.0?}", start.elapsed());
    }
    println!("longest wait after cancel: {worst:.1} ms");
    assert!(worst < 50.0);
}
#[test]
#[ignore = "slow without --release"]
fn bench_all() {
    for (name, p) in boards() {
        let s = measure(name, &p);
        assert_eq!((s.failed, s.new), (0, vec![]), "{name}");
        assert!(s.ratio < 1.2, "{name}: {}", s.ratio);
    }
}

/// A BGA with 8 x 8 balls at 0.5 mm: nothing fits between its balls with these rules.
fn hopeless() -> Project {
    let limits = Limits {
        clearance: Some(Nm::mm(0.1)),
        width: Some((Nm::mm(0.1), Nm::mm(0.1), Nm::mm(3.))),
        via: Some((Nm::mm(0.45), Nm::mm(0.2))),
        ..Default::default()
    };
    let mut b = Bench::new(30., 24., &[F_CU, G1, P2, B_CU], limits);
    let name = |i: usize| format!("S{i}");
    let at = |i: usize| (i as f64 - 3.5) * 0.5;
    let balls: Vec<Land> = (0..64)
        .map(|i| (format!("{}", i + 1), at(i % 8), at(i / 8), 0.3, 0.3, None))
        .collect();
    let nets: Vec<String> = (0..64).map(name).collect();
    let nets: Vec<&str> = nets.iter().map(String::as_str).collect();
    b.put(&balls, (8., 10.), 0, &nets);
    b.header((18., 3.), 4, &nets[..32]);
    b.p
}

#[test]
fn a_hopeless_bga_says_what_does_not_fit() {
    let p = hopeless();
    let r = tests::run(&p);
    assert_eq!(tests::apply(&p, &r).1, vec![]);
    // The outer balls get out, the inner ones do not.
    let open: BTreeSet<&str> = r.open.iter().map(|o| o.net.0.as_str()).collect();
    let inner = |i: usize| (1..7).contains(&(i % 8)) && (1..7).contains(&(i / 8));
    for i in 0..32 {
        let mine: Vec<_> = r
            .open
            .iter()
            .filter(|o| o.net == net(&format!("S{i}")))
            .collect();
        assert_eq!(
            open.contains(format!("S{i}").as_str()),
            inner(i),
            "S{i}: {mine:?}"
        );
    }
    let one = r.open.iter().find(|o| o.pin == "X1.19").unwrap();
    println!("{}", one.why);
    assert!(
        one.why
            .contains("a 0.1 mm track with 0.1 mm clearance needs 0.3 mm"),
        "{one:?}"
    );
    assert!(one.why.contains("are 0.2 mm apart"), "{one:?}");
    assert!(
        one.why
            .contains("no via fits beside the pad: a 0.46 mm/0.2 mm via"),
        "{one:?}"
    );
}
/// A USB connector, a part on the way and a controller, with other nets around the pair.
fn usb(gap: f64, length: Option<(Nm, Nm)>) -> Project {
    let mut b = Bench::new(50., 30., &[F_CU, B_CU], Limits::default());
    b.class(&["VBUS"], (0.2, 0.5, 3.));
    let row = |n: usize| -> Vec<Land> {
        (0..n)
            .map(|i| (format!("{}", i + 1), 0., i as f64 * 0.5, 1.2, 0.3, None))
            .collect()
    };
    b.put(&row(5), (4., 6.), 0, &["VBUS", "D_N", "D_P", "ID", "GND"]);
    b.tiny((14., 12.), 0, "D_N", "DM");
    b.tiny((14., 11.), 0, "D_P", "DP");
    b.put(
        &row(8),
        (40., 20.),
        0,
        &["A", "B", "DM", "DP", "C", "GND", "VBUS", "ID"],
    );
    b.header((20., 25.), 4, &["A", "B", "C", "VBUS"]);
    for (x, y) in [("D_N", "D_P"), ("DM", "DP")] {
        let limits = Limits {
            pair_gap: Some(Nm::mm(gap)),
            length,
            ..Default::default()
        };
        let id = RuleId(b.p.rules.len() as u128 + 1);
        let scope = Scope::Pair(net(x), net(y));
        b.p.rules.insert(
            id,
            Rule {
                name: x.into(),
                scope,
                limits,
            },
        );
    }
    b.p
}
#[test]
fn a_pair_is_routed_side_by_side() {
    let p = usb(0.2, Some((Nm::mm(1.), Nm::mm(100.))));
    let s = measure("usb", &p);
    assert_eq!((s.failed, s.new), (0, vec![]));
    let r = tests::run(&p);
    assert_eq!(r.messages, Vec::<String>::new());
    let again = tests::run(&p);
    assert_eq!((&r.tracks, &r.vias), (&again.tracks, &again.vias));
}
#[test]
fn the_shorter_track_of_a_pair_gets_a_meander() {
    // The ways are 14.18 / 15.68 mm and 32.25 / 33.75 mm long.
    let mut p = usb(0.2, Some((Nm::mm(33.2), Nm::mm(33.8))));
    let first = p.rules.values_mut().find(|r| r.name == "D_N").unwrap();
    first.limits.length = Some((Nm::mm(15.2), Nm::mm(15.8)));
    let s = measure("usb, equal", &p);
    assert_eq!((s.failed, s.new), (0, vec![]));
}

#[test]
fn a_pair_far_from_the_origin_is_routed_the_same_way() {
    let near = usb(0.2, None);
    let by = Pt::new(1_000_000_000_000, -1_000_000_000_000);
    let mut far = near.clone();
    let b = far.board.as_mut().unwrap();
    b.footprints.values_mut().for_each(|f| f.at = f.at + by);
    if let DrawingKind::Poly(p) = &mut b.outline[0].kind {
        p.outer.iter_mut().for_each(|p| *p = *p + by);
    }
    let (a, z) = (tests::run(&near), tests::run(&far));
    assert_eq!((&a.failed, &a.messages), (&vec![], &vec![]));
    assert_eq!((&z.failed, &z.messages), (&vec![], &vec![]));
    assert_eq!(
        (a.tracks.len(), a.vias.len()),
        (z.tracks.len(), z.vias.len())
    );
    assert_eq!(tests::apply(&far, &z).1, vec![]);
}
/// Two pairs that no rule can serve: the pads of one end are on the other side of the board, or the gap is too narrow.
#[test]
fn a_pair_without_a_way_is_routed_as_two_tracks_and_says_so() {
    let mut p = usb(0.2, None);
    let b = p.board.as_mut().unwrap();
    b.footprints.values_mut().next().unwrap().back = true;
    let r = tests::run(&p);
    assert!(r.failed.is_empty(), "{:?}", r.open);
    let m = "D_N and D_P are routed as separate tracks, not as a pair: their ends are on different layers";
    assert!(r.messages[0].starts_with(m), "{:?}", r.messages);
    // By name, in a class with a gap.
    let mut p = usb(0.2, None);
    p.rules.retain(|_, r| !matches!(r.scope, Scope::Pair(..)));
    assert_eq!(
        pairs::find(&p, &[(net("DP"), vec![]), (net("DM"), vec![])].into()),
        vec![]
    );
    let class = NetClass {
        soft_width: false,
        soft_via: false,

        name: "usb".into(),
        nets: vec![net("D_P"), net("D_N"), net("DP"), net("DM")],
        limits: Limits {
            pair_gap: Some(Nm::mm(0.2)),
            ..Default::default()
        },
    };
    p.classes.insert(ClassId(1), class);
    let all = ["D_P", "D_N", "DP", "DM"].map(|n| (net(n), vec![])).into();
    let want = vec![(net("DP"), net("DM")), (net("D_P"), net("D_N"))];
    assert_eq!(pairs::find(&p, &all), want);
}
#[test]
fn what_can_be_routed_of_a_net_is_routed() {
    // The third pad of A stands in a fence on both layers.
    let mut b = Bench::new(30., 20., &[F_CU, B_CU], Limits::default());
    for x in [4., 10.] {
        b.chip((x, 4.), 0, "A", "");
    }
    b.chip((22., 14.), 0, "A", "");
    for (x, y, w, h) in [
        (21.5, 11.6, 5., 0.5),
        (21.5, 16.4, 5., 0.5),
        (19., 14., 0.5, 5.),
        (24., 14., 0.5, 5.),
    ] {
        b.put(
            &[("1".into(), 0., 0., w, h, Some(0.3))],
            (x, y),
            0,
            &["GND"],
        );
    }
    let b = &mut b;
    b.p.board
        .as_mut()
        .unwrap()
        .footprints
        .values_mut()
        .skip(3)
        .for_each(|f| {
            f.nets.values_mut().for_each(|n| *n = net("W"));
        });
    let r = tests::run(&b.p);
    let open: Vec<&str> = r
        .open
        .iter()
        .filter(|o| o.net == net("A"))
        .map(|o| o.pin.as_str())
        .collect();
    assert_eq!(open, ["X3.1"], "{:?}", r.open);
    let a = r.failed.iter().find(|f| f.0 == net("A")).unwrap();
    assert!(a.1.starts_with("1 of 3 pins stay open, X3.1: "), "{a:?}");
    assert!(r.tracks.iter().any(|t| t.net == Some(net("A"))));
    assert_eq!(tests::apply(&b.p, &r).1, vec![]);
}
