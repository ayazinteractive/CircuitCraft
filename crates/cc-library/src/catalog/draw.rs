//! Symbols: a shape for what has one, a box for the rest. Coordinates are in tenths of the pin grid, y downwards.
use crate::shape::GRID;
use cc_model::*;
use std::f64::consts::PI;

const LINE: Nm = Nm(150_000);

/// What a part looks like and which pins it has.
#[derive(Clone, Debug)]
pub(super) struct Kind {
    shape: String,
    pins: Vec<Pin>,
}
/// Two pins of a passive part or a diode, or three of a transistor, by what they do.
fn defaults(shape: &str) -> &'static str {
    match shape {
        "diode" | "schottky" | "zener" | "led" => "K1 A2",
        "resistor" | "capacitor" | "electrolytic" | "inductor" | "bead" | "fuse" | "crystal"
        | "button" => "A1 B2",
        "pot" => "A1 W2 B3",
        "crystal4" => "A1 G2 B3 G4",
        "point" => "A1",
        "opamp2" | "comparator2" => "1 2 3 4 5 6 7 8",
        "opamp4" => "1 2 3 4 5 6 7 8 9 10 11 12 13 14",
        _ => "",
    }
}
impl Kind {
    pub fn read(text: &str) -> Self {
        let (shape, pins) = text.split_once(' ').unwrap_or((text, ""));
        let pins = if shape == "box" {
            boxed(pins)
        } else {
            let pins = if pins.is_empty() {
                defaults(shape)
            } else {
                pins
            };
            // "D5,6,7,8": several pins of the package that are one pin of the symbol.
            let several = pins.split_whitespace().flat_map(|p| {
                let role = p.trim_end_matches(|c: char| c.is_ascii_digit() || c == ',');
                let numbers = p[role.len()..].split(',');
                numbers.map(|n| bare(n, role)).collect::<Vec<_>>()
            });
            several.collect()
        };
        Kind {
            shape: shape.into(),
            pins,
        }
    }
    /// A connector: pins on one side of a box, or on both.
    pub fn strip(rows: u32, n: u32) -> Self {
        Kind {
            shape: if rows == 1 { "row" } else { "rows" }.into(),
            pins: (1..=rows * n)
                .map(|i| bare(&i.to_string(), &i.to_string()))
                .collect(),
        }
    }
    pub fn count(&self) -> u32 {
        self.pins.len() as u32
    }
    /// The letter of the designator.
    pub fn prefix(&self) -> &'static str {
        match self.shape.as_str() {
            "resistor" => "R",
            "capacitor" | "electrolytic" => "C",
            "inductor" => "L",
            "bead" => "FB",
            "fuse" => "F",
            "pot" => "RV",
            "crystal" | "crystal4" => "Y",
            "diode" | "schottky" | "zener" | "led" => "D",
            "npn" | "pnp" | "nmos" | "pmos" => "Q",
            "button" => "SW",
            "hole" => "H",
            "point" => "TP",
            "row" | "rows" => "J",
            _ => "U",
        }
    }
    fn numbers(&self, role: &str) -> Vec<&str> {
        let own = self.pins.iter().filter(|p| p.name == role);
        own.map(|p| p.number.as_str()).collect()
    }
    /// A model from the values in the datasheet: close enough to see how a circuit works, not one of the maker.
    pub fn model(&self, name: &str, extra: &str) -> Option<SpiceModel> {
        let first = |role: &str| self.numbers(role).first().map(|n| n.to_string());
        let nodes = |roles: &[&str]| roles.iter().map(|r| first(r)).collect::<Option<Vec<_>>>();
        let value = |key: &str| {
            let mut all = extra.split_whitespace().filter_map(|w| w.split_once('='));
            all.find(|x| x.0 == key).map(|x| x.1)
        };
        // A name that SPICE takes: letters, digits and underscores.
        let id: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let id = format!("CC_{id}");
        let plain = |element, nodes| {
            Some(SpiceModel {
                element,
                nodes,
                card: None,
            })
        };
        let card = |element, nodes, card: String| {
            Some(SpiceModel {
                element,
                nodes,
                card: Some(card),
            })
        };
        let at = |key: &str| {
            let (a, b) = value(key)?.split_once('@')?;
            Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?))
        };
        match self.shape.as_str() {
            "resistor" => plain('R', nodes(&["A", "B"])?),
            "capacitor" | "electrolytic" => plain('C', nodes(&["A", "B"])?),
            "inductor" => plain('L', nodes(&["A", "B"])?),
            "diode" | "schottky" | "led" => {
                let (v, i) = at("vf")?;
                let n: f64 = value("n")?.parse().ok()?;
                // A tenth of the voltage drops on the resistance.
                let rs = 0.1 * v / i;
                let is = i / (((v - i * rs) / (n * 0.02585)).exp() - 1.0);
                let bv = value("bv").unwrap_or("5");
                let more = [("cj", "CJO"), ("tt", "TT")];
                let more =
                    more.map(|(k, s)| value(k).map_or(String::new(), |v| format!(" {s}={v}")));
                let text = format!(
                    ".model {id} D(IS={is:.3e} N={n} RS={rs:.3e} BV={bv} IBV=10u{})",
                    more.concat()
                );
                card('D', nodes(&["A", "K"])?, text)
            }
            "zener" => {
                let v: f64 = value("vz")?.parse().ok()?;
                let text = format!(".model {id} D(IS=1e-14 N=1.1 RS=2 BV={v} IBV=5m CJO=100p)");
                card('D', nodes(&["A", "K"])?, text)
            }
            "npn" | "pnp" => {
                let (hfe, vaf, cj) = (value("hfe")?, value("vaf")?, value("cj")?);
                let kind = self.shape.to_uppercase();
                let text = format!(
                    ".model {id} {kind}(IS=1e-14 BF={hfe} VAF={vaf} BR=4 RB=10 RC=0.5 CJE={cj} CJC={cj} TF=400p TR=50n)"
                );
                card('Q', nodes(&["C", "B", "E"])?, text)
            }
            "nmos" | "pmos" => {
                let vth: f64 = value("vth")?.parse().ok()?;
                let (rds, vgs) = at("rds")?;
                let kp = 1.0 / (rds * (vgs - vth));
                let sign = if self.shape == "pmos" { "-" } else { "" };
                let text = format!(
                    ".model {id} {}(LEVEL=1 VTO={sign}{vth} KP={kp:.4} LAMBDA=0.01)",
                    self.shape.to_uppercase()
                );
                // The body terminal is tied to the source.
                card('M', nodes(&["D", "G", "S", "S"])?, text)
            }
            shape if shape.starts_with("opamp") => {
                let amps = self.amplifiers();
                let (plus, minus) = self.supply()?;
                let pins: Vec<String> = self.pins.iter().map(|p| p.number.clone()).collect();
                let used: Vec<&String> = pins
                    .iter()
                    .filter(|n| {
                        let own = amps.iter().flatten().any(|a| a == *n);
                        own || **n == plus || **n == minus
                    })
                    .collect();
                let list: Vec<String> = used.iter().map(|n| format!("p{n}")).collect();
                let mut text = format!(".subckt {id} {}\n", list.join(" "));
                for (k, [out, inp, inn]) in amps.iter().enumerate() {
                    text += &format!(
                        "Rin{k} p{inp} p{inn} 10Meg\n\
                         B{k} x{k} 0 V=(V(p{plus})+V(p{minus}))/2+(V(p{plus})-V(p{minus}))/2*tanh(1e5*(V(p{inp})-V(p{inn})))\n\
                         Rp{k} x{k} y{k} 1k\nCp{k} y{k} 0 1n\nE{k} z{k} 0 y{k} 0 1\nRo{k} z{k} p{out} 75\n"
                    );
                }
                text += &format!(".ends {id}");
                card('X', used.into_iter().cloned().collect(), text)
            }
            _ => None,
        }
    }
    #[cfg(test)]
    pub fn shape(&self) -> &str {
        &self.shape
    }
    /// For a test: the node of each pin when every amplifier follows the node "in".
    #[cfg(test)]
    pub fn followers(&self) -> impl Fn(&str, usize) -> String {
        let (amps, supply) = (self.amplifiers(), self.supply().unwrap());
        move |pin, i| match amps.iter().position(|a| a.iter().any(|n| n == pin)) {
            Some(k) if amps[k][1] == pin => "in".into(),
            Some(0) => format!("o{i}"),
            Some(k) => format!("o{i}_{k}"),
            None if supply.0 == pin => "vcc".into(),
            None => "vee".into(),
        }
    }
    /// Output, plus and minus input of every amplifier.
    fn amplifiers(&self) -> Vec<[String; 3]> {
        let own = |v: [&str; 3]| v.map(String::from);
        match self.shape.as_str() {
            "opamp2" | "comparator2" => vec![own(["1", "3", "2"]), own(["7", "5", "6"])],
            "opamp4" => vec![
                own(["1", "3", "2"]),
                own(["7", "5", "6"]),
                own(["8", "10", "9"]),
                own(["14", "12", "13"]),
            ],
            _ => ["O", "P", "N"]
                .map(|r| self.numbers(r).first().map(|n| n.to_string()))
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .and_then(|v| v.try_into().ok())
                .into_iter()
                .collect(),
        }
    }
    fn supply(&self) -> Option<(String, String)> {
        let (a, b) = match self.shape.as_str() {
            "opamp2" | "comparator2" => ("8", "4"),
            "opamp4" => ("4", "11"),
            _ => (*self.numbers("V").first()?, *self.numbers("G").first()?),
        };
        Some((a.into(), b.into()))
    }
}
fn bare(number: &str, name: &str) -> Pin {
    Pin {
        number: number.into(),
        name: name.into(),
        at: Pt::default(),
        dir: Angle(0),
        kind: PinKind::Passive,
        unit: 0,
        hidden: false,
    }
}
/// The pins of a box: a mark for what they do, "GPB0..7" for eight of them, "SH:SHIELD" with its number.
fn boxed(text: &str) -> Vec<Pin> {
    let mut out: Vec<Pin> = Vec::new();
    for word in text.split_whitespace() {
        let (number, word) = match word.split_once(':') {
            Some((n, w)) => (Some(n), w),
            None => (None, word),
        };
        use PinKind::*;
        let (kind, name) = match word.chars().next() {
            Some('^') => (PowerIn, &word[1..]),
            Some('!') => (PowerOut, &word[1..]),
            Some('<') => (Input, &word[1..]),
            Some('>') => (Output, &word[1..]),
            Some('=') => (Bidirectional, &word[1..]),
            Some('%') => (OpenCollector, &word[1..]),
            Some('~') => (NoConnect, "NC"),
            _ => (Passive, word),
        };
        let run = name.split_once("..").and_then(|(a, b)| {
            let stem = a.trim_end_matches(|c: char| c.is_ascii_digit());
            let (from, to): (u32, u32) = (a[stem.len()..].parse().ok()?, b.parse().ok()?);
            let all: Vec<u32> = match from <= to {
                true => (from..=to).collect(),
                false => (to..=from).rev().collect(),
            };
            Some(all.into_iter().map(|n| format!("{stem}{n}")).collect())
        });
        for name in run.unwrap_or_else(|| vec![name.trim_end_matches('_').to_string()]) {
            let next = (out.len() + 1).to_string();
            out.push(Pin {
                kind,
                ..bare(number.unwrap_or(&next), &name)
            });
        }
    }
    out
}
fn t(x: f64, y: f64) -> Pt {
    let unit = GRID as f64 / 10.0;
    Pt::new((x * unit).round() as i64, (y * unit).round() as i64)
}
fn drawing(kind: DrawingKind) -> Drawing {
    Drawing {
        layer: LayerId::default(),
        width: LINE,
        kind,
    }
}
fn path(p: &[(f64, f64)]) -> Vec<Drawing> {
    let line = |w: &[(f64, f64)]| {
        let (a, b) = (t(w[0].0, w[0].1), t(w[1].0, w[1].1));
        drawing(DrawingKind::Seg(Seg::Line { a, b }))
    };
    p.windows(2).map(line).collect()
}
fn ring(x: f64, y: f64, r: f64) -> Drawing {
    drawing(DrawingKind::Circle {
        c: t(x, y),
        r: Nm((r * GRID as f64 / 10.0) as i64),
    })
}
fn area(p: &[(f64, f64)]) -> Drawing {
    drawing(DrawingKind::Poly(Poly {
        outer: p.iter().map(|q| t(q.0, q.1)).collect(),
        holes: Vec::new(),
    }))
}
/// The triangle of an arrow with its tip at `at`, pointing at `angle` degrees.
fn arrow(at: (f64, f64), angle: f64) -> Drawing {
    let corner = |turn: f64, r: f64| {
        let a = (angle + turn) * PI / 180.0;
        (at.0 + r * a.cos(), at.1 + r * a.sin())
    };
    area(&[at, corner(155.0, 4.5), corner(205.0, 4.5)])
}
/// The drawing of a part and where its pins are, by what they do.
type Shape = (Vec<Drawing>, Vec<(&'static str, (i64, i64), i32)>);
fn upright(body: Vec<Drawing>, from: f64, roles: [&'static str; 2]) -> Shape {
    let wires = [
        path(&[(0.0, -20.0), (0.0, -from)]),
        path(&[(0.0, from), (0.0, 20.0)]),
    ]
    .concat();
    let pins = vec![(roles[0], (0, -2), 90), (roles[1], (0, 2), 270)];
    ([wires, body].concat(), pins)
}
fn shape(name: &str) -> Shape {
    let bar = |y: f64| path(&[(-8.0, y), (8.0, y)]);
    let case = |w: f64, h: f64| path(&[(-w, -h), (w, -h), (w, h), (-w, h), (-w, -h)]);
    // The anode is on top.
    let diode = || vec![area(&[(-7.0, -6.0), (7.0, -6.0), (0.0, 6.0)])];
    let two = ["A", "B"];
    match name {
        "resistor" => upright(case(5.0, 12.0), 12.0, two),
        "capacitor" => upright([bar(-2.0), bar(2.0)].concat(), 2.0, two),
        "electrolytic" => {
            let plus = [
                path(&[(-9.0, -7.0), (-4.0, -7.0)]),
                path(&[(-6.5, -9.5), (-6.5, -4.5)]),
            ];
            let plates = [
                case(8.0, 1.5)
                    .iter()
                    .map(|d| {
                        let by = t(0.0, -3.0);
                        drawing(crate::shape::moved(&d.kind, by))
                    })
                    .collect(),
                vec![area(&[(-8.0, 1.5), (8.0, 1.5), (8.0, 4.5), (-8.0, 4.5)])],
            ];
            upright([plus.concat(), plates.concat()].concat(), 4.5, two)
        }
        "inductor" | "bead" => {
            if name == "bead" {
                return upright(
                    [case(5.0, 9.0), path(&[(-9.0, 6.0), (9.0, -6.0)])].concat(),
                    9.0,
                    two,
                );
            }
            let turn = |y: f64| {
                let (a, mid, b) = (t(0.0, y - 3.0), t(3.0, y), t(0.0, y + 3.0));
                drawing(DrawingKind::Seg(Seg::Arc { a, mid, b }))
            };
            upright([-9.0, -3.0, 3.0, 9.0].map(turn).to_vec(), 12.0, two)
        }
        "fuse" => upright(
            [case(4.0, 10.0), path(&[(0.0, -10.0), (0.0, 10.0)])].concat(),
            10.0,
            two,
        ),
        "crystal" | "crystal4" => {
            let body = [bar(-7.0), bar(7.0), case(8.0, 4.0)].concat();
            let (mut body, mut pins) = upright(body, 7.0, two);
            if name == "crystal4" {
                body.extend(path(&[(20.0, 0.0), (12.0, 0.0)]));
                body.extend(path(&[(12.0, -10.0), (12.0, 10.0)]));
                pins.push(("G", (2, 0), 0));
            }
            (body, pins)
        }
        "pot" => {
            let (mut body, mut pins) = upright(case(5.0, 12.0), 12.0, two);
            body.extend(path(&[(20.0, 0.0), (6.0, 0.0)]));
            body.push(arrow((5.0, 0.0), 180.0));
            pins.push(("W", (2, 0), 0));
            (body, pins)
        }
        "button" => {
            let body = [
                path(&[(5.0, -8.0), (5.0, 8.0)]),
                path(&[(5.0, 0.0), (10.0, 0.0)]),
                vec![ring(0.0, -7.0, 1.5), ring(0.0, 7.0, 1.5)],
            ];
            upright(body.concat(), 8.5, two)
        }
        "diode" => upright(
            [diode(), path(&[(-7.0, 6.0), (7.0, 6.0)])].concat(),
            6.0,
            ["A", "K"],
        ),
        "schottky" => {
            let end = path(&[
                (-4.5, 8.5),
                (-7.0, 8.5),
                (-7.0, 6.0),
                (7.0, 6.0),
                (7.0, 3.5),
                (4.5, 3.5),
            ]);
            upright([diode(), end].concat(), 6.0, ["A", "K"])
        }
        "zener" => {
            let end = path(&[(-9.0, 9.0), (-7.0, 6.0), (7.0, 6.0), (9.0, 3.0)]);
            upright([diode(), end].concat(), 6.0, ["A", "K"])
        }
        "led" => {
            let light = [
                path(&[(8.0, -2.0), (14.0, -7.0)]),
                path(&[(8.0, 4.0), (14.0, -1.0)]),
                vec![arrow((14.5, -7.5), -40.0), arrow((14.5, -1.5), -40.0)],
            ];
            let body = [diode(), path(&[(-7.0, 6.0), (7.0, 6.0)]), light.concat()];
            upright(body.concat(), 6.0, ["A", "K"])
        }
        // The emitter of a PNP and the source of a P-channel part are on top, at the positive side.
        "npn" | "pnp" => {
            let body = [
                path(&[(-20.0, 0.0), (0.0, 0.0)]),
                path(&[(0.0, -8.0), (0.0, 8.0)]),
                path(&[(0.0, -3.0), (10.0, -10.0), (10.0, -20.0)]),
                path(&[(0.0, 3.0), (10.0, 10.0), (10.0, 20.0)]),
                vec![match name {
                    "npn" => arrow((8.5, 9.0), 35.0),
                    _ => arrow((1.5, -4.0), 145.0),
                }],
            ];
            let ends = if name == "npn" {
                ["C", "E"]
            } else {
                ["E", "C"]
            };
            let pins = vec![
                ("B", (-2, 0), 180),
                (ends[0], (1, -2), 90),
                (ends[1], (1, 2), 270),
            ];
            (body.concat(), pins)
        }
        "nmos" | "pmos" => {
            let n = name == "nmos";
            // The source is below in an N-channel part.
            let s = if n { 1.0 } else { -1.0 };
            let body = [
                path(&[(-20.0, 0.0), (-3.0, 0.0)]),
                path(&[(-3.0, -7.0), (-3.0, 7.0)]),
                path(&[(0.0, -9.0), (0.0, -4.0)]),
                path(&[(0.0, -2.5), (0.0, 2.5)]),
                path(&[(0.0, 4.0), (0.0, 9.0)]),
                path(&[(0.0, -6.5), (10.0, -6.5), (10.0, -20.0)]),
                path(&[(0.0, 6.5), (10.0, 6.5), (10.0, 20.0)]),
                path(&[(0.0, 0.0), (10.0, 0.0), (10.0, s * 6.5)]),
                vec![if n {
                    arrow((1.0, 0.0), 180.0)
                } else {
                    arrow((8.0, 0.0), 0.0)
                }],
            ];
            let ends = if n { ["D", "S"] } else { ["S", "D"] };
            let pins = vec![
                ("G", (-2, 0), 180),
                (ends[0], (1, -2), 90),
                (ends[1], (1, 2), 270),
            ];
            (body.concat(), pins)
        }
        "hole" => (vec![ring(0.0, 0.0, 10.0), ring(0.0, 0.0, 6.0)], vec![]),
        "point" => {
            let body = [
                vec![ring(0.0, -12.0, 4.0)],
                path(&[(0.0, -8.0), (0.0, 0.0)]),
            ]
            .concat();
            (body, vec![("A", (0, 0), 270)])
        }
        _ => (vec![], vec![]),
    }
}
/// Pins and drawings of a part; the rest is for the caller.
pub(super) fn symbol(kind: &Kind) -> Part {
    match kind.shape.as_str() {
        "box" => return pin_box(&kind.pins),
        "row" | "rows" => return connector(kind),
        s if s.starts_with("opamp") || s == "comparator2" => return amplifiers(kind),
        _ => {}
    }
    let (drawings, places) = shape(&kind.shape);
    let pins = kind.pins.iter().filter_map(|p| {
        let (_, at, dir) = places.iter().find(|x| x.0 == p.name)?;
        Some(Pin {
            at: Pt::new(at.0 * GRID, at.1 * GRID),
            dir: Angle(dir * 1000),
            kind: match p.name.as_str() {
                "G" if kind.shape.ends_with("mos") => PinKind::Input,
                "B" if matches!(kind.shape.as_str(), "npn" | "pnp") => PinKind::Input,
                _ => PinKind::Passive,
            },
            ..p.clone()
        })
    });
    Part {
        pins: pins.collect(),
        drawings,
        hide_names: true,
        // The numbers of a resistor say nothing.
        hide_numbers: !matches!(
            kind.shape.as_str(),
            "npn" | "pnp" | "nmos" | "pmos" | "pot" | "crystal4"
        ),
        ..Part::default()
    }
}
fn is_ground(name: &str) -> bool {
    let name = name.trim_start_matches(['A', 'D', 'P', 'U']);
    ["GND", "VSS", "VEE", "V-", "EP", "COM"]
        .iter()
        .any(|g| name.starts_with(g))
}
/// Half of the height of a box and of its width, in grid steps.
fn outline(w: i64, h: i64) -> Drawing {
    let (w, h) = (w as f64 * 10.0, h as f64 * 10.0);
    area(&[(-w, -h), (w, -h), (w, h), (-w, h)])
}
fn side_pin(p: &Pin, right: bool, w: i64, y: i64) -> (Pin, Vec<Drawing>) {
    let side = if right { 1 } else { -1 };
    let wire = path(&[
        ((side * w * 10) as f64, (y * 10) as f64),
        ((side * (w + 2) * 10) as f64, (y * 10) as f64),
    ]);
    let pin = Pin {
        at: Pt::new(side * (w + 2) * GRID, y * GRID),
        dir: Angle(if right { 0 } else { 180_000 }),
        ..p.clone()
    };
    (pin, wire)
}
/// Supplies, inputs and grounds on the left, what comes out on the right; long lists are shared out.
fn pin_box(pins: &[Pin]) -> Part {
    use PinKind::*;
    let supply = |p: &&Pin| p.kind == PowerIn && !is_ground(&p.name);
    let ground = |p: &&Pin| p.kind == PowerIn && is_ground(&p.name);
    let input = |p: &&Pin| p.kind == Input;
    let rest = |p: &&Pin| !supply(p) && !ground(p) && !input(p) && p.kind != NoConnect;
    let all = |f: &dyn Fn(&&Pin) -> bool| pins.iter().filter(f).collect::<Vec<_>>();
    let (supplies, grounds) = (all(&supply), all(&ground));
    let (mut left, mut right) = (all(&input), all(&rest));
    let unused = all(&|p: &&Pin| p.kind == NoConnect);
    let fixed = supplies.len() + grounds.len();
    let mut more = Vec::new();
    while right.len() > fixed + left.len() + more.len() + 1 {
        more.push(right.remove(0));
    }
    left.extend(more);
    while left.len() + fixed > right.len() + 2 && left.len() > 8 {
        // Only inputs: a decoder or a converter with many channels.
        right.extend(left.pop());
    }
    let groups = |v: Vec<Vec<&Pin>>| {
        let mut out: Vec<Option<Pin>> = Vec::new();
        for g in v.into_iter().filter(|g| !g.is_empty()) {
            if !out.is_empty() {
                out.push(None);
            }
            out.extend(g.into_iter().cloned().map(Some));
        }
        out
    };
    let left = groups(vec![supplies, left, grounds]);
    let right = groups(vec![right, unused]);
    // A name takes about two thirds of a grid step for each letter.
    let long = |v: &[Option<Pin>]| {
        let names = v.iter().flatten().map(|p| p.name.chars().count());
        names.max().unwrap_or(0) as i64
    };
    let w = ((long(&left) + long(&right)) * 7 / 20 + 2).max(4);
    let rows = left.len().max(right.len()) as i64;
    let mut part = Part {
        drawings: vec![outline(w, rows + 1)],
        ..Part::default()
    };
    for (list, is_right) in [(left, false), (right, true)] {
        for (i, p) in list.into_iter().enumerate() {
            let Some(p) = p else { continue };
            let (pin, wire) = side_pin(&p, is_right, w, 2 * i as i64 - rows + 1);
            part.pins.push(pin);
            part.drawings.extend(wire);
        }
    }
    part
}
fn connector(kind: &Kind) -> Part {
    let double = kind.shape == "rows";
    let rows = kind.pins.len().div_ceil(if double { 2 } else { 1 }) as i64;
    let w = if double { 2 } else { 1 };
    let mut part = Part {
        drawings: vec![outline(w, rows)],
        hide_names: true,
        ..Part::default()
    };
    for (i, p) in kind.pins.iter().enumerate() {
        let right = double && i % 2 == 1;
        let row = if double { i / 2 } else { i } as i64;
        let (pin, wire) = side_pin(p, right, w, 2 * row - rows + 1);
        part.pins.push(pin);
        part.drawings.extend(wire);
    }
    part
}
/// A triangle for every amplifier and one unit for their common supply.
fn amplifiers(kind: &Kind) -> Part {
    let amps = kind.amplifiers();
    let Some((plus, minus)) = kind.supply() else {
        return Part::default();
    };
    let triangle = || {
        [
            vec![area(&[(-20.0, -25.0), (25.0, 0.0), (-20.0, 25.0)])],
            path(&[(-40.0, -10.0), (-20.0, -10.0)]),
            path(&[(-40.0, 10.0), (-20.0, 10.0)]),
            path(&[(25.0, 0.0), (40.0, 0.0)]),
            path(&[(-17.0, -10.0), (-11.0, -10.0)]),
            path(&[(-14.0, -13.0), (-14.0, -7.0)]),
            path(&[(-17.0, 10.0), (-11.0, 10.0)]),
        ]
        .concat()
    };
    let wires = |top: f64| {
        [
            path(&[(0.0, -40.0), (0.0, -top)]),
            path(&[(0.0, top), (0.0, 40.0)]),
        ]
        .concat()
    };
    let pin = |number: &str, name: String, at: (i64, i64), dir, kind, unit| Pin {
        at: Pt::new(at.0 * GRID, at.1 * GRID),
        dir: Angle(dir * 1000),
        kind,
        unit,
        ..bare(number, &name)
    };
    let mut part = Part {
        hide_names: true,
        ..Part::default()
    };
    let one = amps.len() == 1;
    let letters = ["A", "B", "C", "D"];
    for (i, [out, inp, inn]) in amps.iter().enumerate() {
        let unit = if one { 0 } else { i as u8 + 1 };
        let tail = if one { "" } else { letters[i % 4] };
        let output = match kind.shape.as_str() {
            "comparator2" => PinKind::OpenCollector,
            _ => PinKind::Output,
        };
        part.pins.extend([
            pin(
                inp,
                format!("IN{tail}+"),
                (-4, -1),
                180,
                PinKind::Input,
                unit,
            ),
            pin(
                inn,
                format!("IN{tail}-"),
                (-4, 1),
                180,
                PinKind::Input,
                unit,
            ),
            pin(out, format!("OUT{tail}"), (4, 0), 0, output, unit),
        ]);
        if !one {
            part.units.push(PartUnit {
                name: String::new(),
                at: Pt::new(0, i as i64 * 8 * GRID),
                drawings: triangle(),
            });
        }
    }
    let unit = if one { 0 } else { amps.len() as u8 + 1 };
    part.pins.extend([
        pin(&plus, "V+".into(), (0, -4), 90, PinKind::PowerIn, unit),
        pin(&minus, "V-".into(), (0, 4), 270, PinKind::PowerIn, unit),
    ]);
    if one {
        part.drawings = [triangle(), wires(14.0)].concat();
    } else {
        part.units.push(PartUnit {
            name: "Supply".into(),
            at: Pt::new(10 * GRID, 4 * GRID),
            drawings: [vec![outline(1, 2)], wires(20.0)].concat(),
        });
    }
    part
}
