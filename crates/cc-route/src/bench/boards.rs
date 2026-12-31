//! Boards as people design them, generated in code. The tests of `cc-engine` use this file too, with real pours.
use cc_model::*;

pub const G1: LayerId = LayerId(1);
pub const P2: LayerId = LayerId(2);
pub const FOUR: &[LayerId] = &[F_CU, G1, P2, B_CU];
/// (number, x, y, w, h, round hole)
pub type Land = (String, f64, f64, f64, f64, Option<f64>);

pub struct Bench {
    pub p: Project,
    pub next: u128,
}
impl Bench {
    pub fn new(w: f64, h: f64, cu: &[LayerId], limits: Limits) -> Self {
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
    pub fn class(&mut self, nets: &[&str], w: (f64, f64, f64)) {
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
    pub fn put(&mut self, lands: &[Land], at: (f64, f64), rot: i32, nets: &[&str]) {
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
    pub fn chip(&mut self, at: (f64, f64), rot: i32, a: &str, b: &str) {
        let l = |n: &str, x| (n.to_string(), x, 0., 0.8, 0.95, None);
        self.put(&[l("1", -0.775), l("2", 0.775)], at, rot, &[a, b]);
    }
    /// 0402 part.
    pub fn tiny(&mut self, at: (f64, f64), rot: i32, a: &str, b: &str) {
        let l = |n: &str, x| (n.to_string(), x, 0., 0.56, 0.62, None);
        self.put(&[l("1", -0.48), l("2", 0.48)], at, rot, &[a, b]);
    }
    /// Pin header, numbered row by row.
    pub fn header(&mut self, at: (f64, f64), cols: usize, nets: &[&str]) {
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
    pub fn dual(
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
    /// A pour over the whole board, not filled yet.
    pub fn zone(&mut self, n: &str, layer: LayerId) {
        let b = self.p.board.as_ref().unwrap();
        let DrawingKind::Poly(o) = &b.outline[0].kind else {
            return;
        };
        let (w, h) = (o.outer[2].x.to_mm(), o.outer[2].y.to_mm());
        let zone = Zone {
            net: Some(net(n)),
            layers: vec![layer],
            outline: rect(0.3, 0.3, w - 0.6, h - 0.6),
            priority: 0,
            keepout: false,
            fill: Default::default(),
            filled_at: None,
        };
        let b = self.p.board.as_mut().unwrap();
        b.zones.insert(ZoneId(b.zones.len() as u128 + 1), zone);
    }
}
pub fn net(s: &str) -> NetName {
    NetName(s.into())
}
pub fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<Pt> {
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

pub fn with_pairs(mut p: Project, pairs: &[(&str, &str)], gap: f64) -> Project {
    for (x, y) in pairs {
        let limits = Limits {
            pair_gap: Some(Nm::mm(gap)),
            ..Default::default()
        };
        let scope = Scope::Pair(net(x), net(y));
        let name = (*x).into();
        let id = RuleId(p.rules.len() as u128 + 1);
        p.rules.insert(
            id,
            Rule {
                name,
                scope,
                limits,
            },
        );
    }
    p
}
/// `n` x `n` balls; the outer `rings` are signals to headers around, the rest is supply on two planes.
pub fn balls(
    n: usize,
    pitch: f64,
    ball: f64,
    rings: usize,
    cu: &[LayerId],
    limits: Limits,
) -> Project {
    let size = 70.;
    let mut b = Bench::new(size, size, cu, limits);
    let ring = |i: usize| (i % n).min(n - 1 - i % n).min((i / n).min(n - 1 - i / n));
    let mid = (n - 1) as f64 / 2.;
    let at = |i: usize| ((i % n) as f64 - mid, (i / n) as f64 - mid);
    let mut order: Vec<usize> = (0..n * n).filter(|i| ring(*i) < rings).collect();
    order.sort_by_key(|&i| ((at(i).1.atan2(at(i).0) * 1e6) as i64, ring(i)));
    let mut names: Vec<String> = (0..n * n)
        .map(|i| {
            if (i % n + i / n).is_multiple_of(2) {
                "GND"
            } else {
                "VCC"
            }
            .to_string()
        })
        .collect();
    for (k, i) in order.iter().enumerate() {
        names[*i] = format!("S{k}");
    }
    let lands: Vec<Land> = (0..n * n)
        .map(|i| {
            let (x, y) = at(i);
            (format!("{}", i + 1), x * pitch, y * pitch, ball, ball, None)
        })
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    b.put(&lands, (size / 2., size / 2.), 0, &names);
    // The angle starts at the left and goes over the top.
    let side = order.len() / 4;
    let first = side / 2;
    let sig: Vec<String> = (0..order.len())
        .map(|k| format!("S{}", (k + order.len() / 2 - first) % order.len()))
        .collect();
    // Right, bottom, left, top; each in the direction of the angle.
    for (s, part) in sig.chunks(side).enumerate().take(4) {
        let lands: Vec<Land> = (0..part.len())
            .map(|i| {
                let t = (i / 2) as f64 * 1.27 - (part.len() / 2 - 1) as f64 * 1.27 / 2.;
                let d = size / 2. - 5. + if i % 2 == 0 { 0. } else { 2. };
                let (x, y) = [(d, t), (-t, d), (-d, -t), (t, -d)][s];
                let (w, h) = if s % 2 == 0 { (1.6, 0.8) } else { (0.8, 1.6) };
                (format!("{}", i + 1), x, y, w, h, None)
            })
            .collect();
        let nets: Vec<&str> = part.iter().map(String::as_str).collect();
        b.put(&lands, (size / 2., size / 2.), 0, &nets);
    }
    b.zone("GND", G1);
    b.zone("VCC", P2);
    b.p
}
pub fn fine() -> Limits {
    Limits {
        clearance: Some(Nm::mm(0.1)),
        width: Some((Nm::mm(0.1), Nm::mm(0.1), Nm::mm(3.))),
        via: Some((Nm::mm(0.4), Nm::mm(0.2))),
        annular: Some(Nm::mm(0.1)),
        ..Default::default()
    }
}
/// A chip with 0.4 mm pitch, two series resistors set apart and a micro USB connector, a few millimetres in all.
pub fn tight_usb() -> Project {
    let limits = Limits {
        clearance: Some(Nm::mm(0.13)),
        width: Some((Nm::mm(0.12), Nm::mm(0.15), Nm::mm(1.))),
        via: Some((Nm::mm(0.5), Nm::mm(0.25))),
        ..Default::default()
    };
    let mut b = Bench::new(22., 20., &[F_CU, B_CU], limits);
    let row = |n: usize, step: f64, w: f64, h: f64| -> Vec<Land> {
        (0..n)
            .map(|i| (format!("{}", i + 1), i as f64 * step, 0., w, h, None))
            .collect()
    };
    let chip = ["SCK", "1V1", "3V3", "3V3", "DP", "DM", "1V1", "3V3", "3V3"];
    b.put(&row(9, 0.4, 0.2, 0.875), (8.4, 11.76), 0, &chip);
    b.put(
        &row(5, 0.65, 0.4, 1.35),
        (8.9, 5.36),
        0,
        &["GND", "ID", "UDP", "UDM", "VBUS"],
    );
    for (at, y, x, z) in [(10., 9.1, "UDP", "DP"), (12., 8.3, "UDM", "DM")] {
        let lands = [("1", -0.51), ("2", 0.51)].map(|(n, d)| (n.into(), 0., d, 0.54, 0.64, None));
        b.put(&lands, (at, y), 0, &[x, z]);
    }
    b.header((2., 3.), 1, &["GND", "VBUS", "3V3", "1V1", "SCK", "ID"]);
    with_pairs(b.p, &[("UDP", "UDM"), ("DP", "DM")], 0.15)
}
/// A USB connector, a part on the way and a controller, with other nets around the pair.
pub fn usb(gap: f64, length: Option<(Nm, Nm)>) -> Project {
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
/// One layer, a wall with two gaps for one track each: the hand-drawn track of A went through the gap that B needs.
pub fn in_the_way() -> Project {
    let mut b = Bench::new(30., 20., &[F_CU], Limits::default());
    let bar = |y: f64, h: f64| ([("1".to_string(), 0., 0., 1., h, None::<f64>)], (15., y));
    for (l, at) in [bar(2., 4.), bar(8.4, 7.), bar(16.4, 7.2)] {
        b.put(&l, at, 0, &[""]);
    }
    // Nothing fits between these pads and the edge.
    for x in [1.2, 28.8] {
        b.put(&[("1".into(), 0., 0., 1.8, 1., None)], (x, 3.), 0, &["A"]);
    }
    b.chip((4., 14.), 0, "", "B");
    b.chip((26., 14.), 0, "B", "");
    let mut p = b.p;
    let (a, z) = (Pt::mm(1.2, 3.), Pt::mm(28.8, 3.));
    let way = [a, Pt::mm(8., 12.35), Pt::mm(22., 12.35), z];
    for (k, w) in way.windows(2).enumerate() {
        let t = Track {
            net: Some(net("A")),
            layer: F_CU,
            width: Nm(250_000),
            seg: Seg::Line { a: w[0], b: w[1] },
            locked: false,
        };
        let b = p.board.as_mut().unwrap();
        b.tracks.insert(TrackId(k as u128 + 1), t);
    }
    p
}
/// The boards that people would design, by name.
pub fn boards() -> [(&'static str, Project); 5] {
    let four = &[F_CU, G1, P2, B_CU];
    [
        ("mcu 2 layers", mcu(&[F_CU, B_CU])),
        ("mcu 4 layers", mcu(four)),
        ("bga 4 layers", bga()),
        ("through-hole", through_hole()),
        ("op-amps", opamps()),
    ]
}
