//! Checks our files with a parser we did not write, and against the plots of KiCad.
//! `routed_board.json` is the divider sample after `route.auto`, one GND via and `pour.fill` on both sides.
use cc_geom::place;
use cc_model::*;
use gerber_parser::gerber_types as gt;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

const KICAD: &str = "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli";
const IN1: LayerId = LayerId(1);
const IN2: LayerId = LayerId(2);

fn sample() -> Project {
    let v: serde_json::Value = serde_json::from_str(include_str!("routed_board.json")).unwrap();
    let mut p: Project = serde_json::from_value(v.clone()).unwrap();
    // The model does not read fills from a file, so they are put back here.
    for (id, z) in &mut p.board.as_mut().unwrap().zones {
        let fill = &v["board"]["zones"][String::from(*id)]["fill"];
        z.fill = serde_json::from_value(fill.clone()).unwrap();
        assert!(!z.fill.is_empty());
    }
    p
}
/// The sample plus one of everything it lacks: pad shapes, angles, the back side, inner layers, arcs and drawings.
fn board() -> Project {
    let mut p = sample();
    let b = p.board.as_mut().unwrap();
    for id in [IN1, IN2] {
        b.layers.push(Layer {
            id,
            name: "Inner".into(),
            kind: LayerKind::Copper,
            thickness: Nm(35_000),
            epsilon_r: None,
        });
    }
    let pad = |n: usize, x, y, rot, size: (f64, f64), shape| Pad {
        margin: Default::default(),
        number: n.to_string(),
        at: Pt::mm(x, y),
        rot: Angle(rot),
        size: Pt::mm(size.0, size.1),
        shape,
        drill: None,
        layers: vec![F_CU, F_MASK, F_PASTE],
    };
    let hole = |w, h, plated| {
        Some(Drill {
            size: Pt::mm(w, h),
            plated,
        })
    };
    let round = PadShape::RoundRect {
        radius: Nm(250_000),
    };
    let l = [
        (-0.5, -0.5),
        (0.7, -0.5),
        (0.7, 0.1),
        (0.0, 0.8),
        (-0.5, 0.8),
    ];
    let mut pads = vec![
        pad(1, -3.0, 0.0, 0, (1.4, 1.0), round),
        pad(2, -1.0, 0.0, 0, (1.0, 1.8), PadShape::Oval),
        pad(3, 1.0, 0.0, 30_000, (1.2, 0.7), PadShape::Rect),
        pad(
            4,
            3.0,
            0.0,
            0,
            (1.0, 1.0),
            PadShape::Polygon(l.map(|(x, y)| Pt::mm(x, y)).into()),
        ),
        pad(5, 0.0, 2.5, 90_000, (2.6, 1.4), PadShape::Oval),
        pad(6, 3.0, 2.5, 0, (1.0, 1.0), PadShape::Round),
        pad(7, -3.0, 2.5, 0, (1.0, 1.0), PadShape::Rect),
    ];
    pads[4].drill = hole(1.6, 0.6, true);
    pads[4].layers = vec![F_CU, B_CU, F_MASK, B_MASK];
    pads[5].drill = hole(1.0, 1.0, false);
    pads[5].layers = vec![];
    // Explicit technical layers: mask but no paste.
    pads[6].layers = vec![F_CU, F_MASK];
    for (i, x, rot, back) in [
        (1, 9.0, 45_000, false),
        (2, 20.0, 90_000, true),
        (3, 31.0, 200_000, true),
    ] {
        let f = Placed {
            symbol: None,
            designator: format!("U{i}"),
            footprint: Footprint {
                name: "Mixed".into(),
                pads: pads.clone(),
                ..Default::default()
            },
            at: Pt::mm(x, 24.0),
            rot: Angle(rot),
            back,
            locked: false,
            nets: BTreeMap::new(),
        };
        b.footprints.insert(FootprintId(1000 + i), f);
    }
    for (i, layer) in [(1, F_CU), (2, IN1), (3, IN2)] {
        let seg = Seg::Arc {
            a: Pt::mm(34.0, 4.0),
            mid: Pt::mm(36.0, 2.0),
            b: Pt::mm(38.0, 4.0),
        };
        let t = Track {
            net: None,
            layer,
            width: Nm(100_000 * i64::from(layer.0 + 2)),
            seg,
            locked: false,
        };
        b.tracks.insert(TrackId(1000 + i), t);
    }
    let via = Via {
        net: None,
        at: Pt::mm(34.0, 4.0),
        size: Nm(700_000),
        drill: Nm(300_000),
        from: F_CU,
        to: IN1,
        locked: false,
    };
    b.vias.insert(ViaId(1000), via);
    let poly = |x: f64| {
        let outer = [(x, 1.0), (x + 2.0, 1.0), (x + 1.0, 3.0)];
        DrawingKind::Poly(Poly {
            outer: outer.map(|(x, y)| Pt::mm(x, y)).into(),
            holes: vec![],
        })
    };
    let circle = |x| DrawingKind::Circle {
        c: Pt::mm(x, 2.0),
        r: Nm(800_000),
    };
    let text = DrawingKind::Text {
        at: Pt::mm(20.0, 28.5),
        text: "Şarj 10µΩ ±5° İığ".into(),
        height: Nm(1_000_000),
        rot: Angle(0),
    };
    for (i, layer, width, kind) in [
        (1, F_CU, 200_000, poly(12.0)),
        (2, B_CU, 0, circle(16.0)),
        (3, B_CU, 300_000, circle(19.0)),
        (4, F_MASK, 0, poly(22.0)),
        (5, B_MASK, 0, circle(26.0)),
        (6, EDGE, 100_000, circle(29.0)),
        (7, F_SILK, 0, text),
    ] {
        let width = Nm(width);
        b.drawings
            .insert(ShapeId(1000 + i), Drawing { layer, width, kind });
    }
    p
}

/// What a plot does, in board coordinates (nm, y down).
#[derive(Debug, Default)]
struct Plot {
    /// (dark, aperture, position)
    flashes: Vec<(bool, String, Pt)>,
    /// (dark, pen, flattened path)
    draws: Vec<(bool, f64, Vec<Pt>)>,
    regions: Vec<(bool, Vec<Pt>)>,
    /// Drawing order: kind and index.
    order: Vec<(u8, usize)>,
}
/// Any parser error or an unknown command fails.
fn read(name: &str, bytes: &[u8]) -> Plot {
    let doc = gerber_parser::parse(std::io::BufReader::new(bytes))
        .unwrap_or_else(|e| panic!("{name}: {:?}", e.1));
    assert!(doc.errors().is_empty(), "{name}: {:?}", doc.errors());
    assert_eq!(doc.units, Some(gt::Unit::Millimeters), "{name}");
    let pens: BTreeMap<i32, String> = doc
        .apertures
        .iter()
        .map(|(k, a)| {
            let text = match a {
                gt::Aperture::Circle(c) => format!("C {}", c.diameter),
                gt::Aperture::Rectangle(r) => format!("R {} {}", r.x, r.y),
                gt::Aperture::Obround(r) => format!("O {} {}", r.x, r.y),
                other => panic!("{name}: {other:?}"),
            };
            (*k, text)
        })
        .collect();
    let mut out = Plot::default();
    let (mut at, mut pen, mut dark) = (Pt::default(), 0, true);
    let mut region: Option<Vec<Pt>> = None;
    let mut mode = gt::InterpolationMode::Linear;
    let mut ended = false;
    let nm = |v: gt::CoordinateNumber| (f64::from(v) * 1e6).round() as i64;
    let to = |c: &Option<gt::Coordinates>, at: Pt| {
        let c = c.as_ref();
        let x = c.and_then(|c| c.x).map_or(at.x.0, nm);
        Pt::new(x, c.and_then(|c| c.y).map_or(at.y.0, |y| -nm(y)))
    };
    let close = |out: &mut Plot, ring: Vec<Pt>, dark| {
        if ring.len() > 1 {
            assert_eq!(ring.first(), ring.last(), "{name}: open contour");
            out.order.push((2, out.regions.len()));
            out.regions.push((dark, ring));
        }
    };
    for c in doc.into_commands() {
        assert!(!ended, "{name}: data after M02");
        match c {
            gt::Command::ExtendedCode(e) => match e {
                gt::ExtendedCode::LoadPolarity(p) => dark = p == gt::Polarity::Dark,
                gt::ExtendedCode::CoordinateFormat(_)
                | gt::ExtendedCode::Unit(_)
                | gt::ExtendedCode::ApertureDefinition(_)
                | gt::ExtendedCode::FileAttribute(_)
                | gt::ExtendedCode::ApertureAttribute(_)
                | gt::ExtendedCode::ObjectAttribute(_)
                | gt::ExtendedCode::DeleteAttribute(_) => {}
                other => panic!("{name}: {other:?}"),
            },
            gt::Command::FunctionCode(gt::FunctionCode::MCode(_)) => ended = true,
            gt::Command::FunctionCode(gt::FunctionCode::GCode(g)) => match g {
                gt::GCode::InterpolationMode(m) => mode = m,
                gt::GCode::RegionMode(true) => region = Some(vec![]),
                gt::GCode::RegionMode(false) => close(&mut out, region.take().unwrap(), dark),
                gt::GCode::Comment(_) | gt::GCode::QuadrantMode(gt::QuadrantMode::Multi) => {}
                other => panic!("{name}: {other:?}"),
            },
            gt::Command::FunctionCode(gt::FunctionCode::DCode(d)) => match d {
                gt::DCode::SelectAperture(n) => {
                    assert!(pens.contains_key(&n), "{name}: D{n}");
                    pen = n;
                }
                gt::DCode::Operation(gt::Operation::Move(c)) => {
                    at = to(&c, at);
                    if let Some(ring) = &mut region {
                        close(&mut out, std::mem::replace(ring, vec![at]), dark);
                    }
                }
                gt::DCode::Operation(gt::Operation::Flash(c)) => {
                    at = to(&c, at);
                    out.order.push((0, out.flashes.len()));
                    out.flashes.push((dark, pens[&pen].clone(), at));
                }
                gt::DCode::Operation(gt::Operation::Interpolate(c, o)) => {
                    let end = to(&c, at);
                    let mut path = vec![at];
                    if mode != gt::InterpolationMode::Linear {
                        let o = o.unwrap();
                        let d = Pt::new(o.x.map_or(0, nm), -o.y.map_or(0, nm));
                        path.extend(arc(
                            at,
                            at + d,
                            end,
                            mode == gt::InterpolationMode::ClockwiseCircular,
                        ));
                    }
                    path.push(end);
                    at = end;
                    match &mut region {
                        Some(r) => r.extend(&path[1..]),
                        None => {
                            let width = pens[&pen].strip_prefix("C ").unwrap().parse().unwrap();
                            out.order.push((1, out.draws.len()));
                            out.draws.push((dark, width, path));
                        }
                    }
                }
            },
        }
    }
    assert!(ended, "{name}: no M02");
    out
}
/// Points between the ends of an arc; a and b on the same point is a full circle.
fn arc(a: Pt, c: Pt, b: Pt, clockwise: bool) -> Vec<Pt> {
    let angle = |p: Pt| ((c.y.0 - p.y.0) as f64).atan2((p.x.0 - c.x.0) as f64);
    let tau = std::f64::consts::TAU;
    let sign = if clockwise { -1.0 } else { 1.0 };
    let mut sweep = (sign * (angle(b) - angle(a))).rem_euclid(tau);
    if a == b {
        sweep = tau;
    }
    let r = cc_geom::dist(a, c);
    assert!(
        (r - cc_geom::dist(b, c)).abs() < 10.0,
        "arc ends are not on one circle"
    );
    (1..64)
        .map(|i| {
            let t = angle(a) + sign * sweep * f64::from(i) / 64.0;
            c + Pt::new((r * t.cos()) as i64, (-r * t.sin()) as i64)
        })
        .collect()
}
fn sorted<T: std::fmt::Debug>(v: impl IntoIterator<Item = T>) -> Vec<String> {
    let mut v: Vec<String> = v.into_iter().map(|x| format!("{x:?}")).collect();
    v.sort();
    v
}

#[test]
fn a_foreign_parser_finds_the_board_model() {
    let p = board();
    let b = p.board.as_ref().unwrap();
    let plots: BTreeMap<String, Plot> = cc_fab::gerbers(&p)
        .unwrap()
        .iter()
        .filter(|(n, _)| n.ends_with(".gbr"))
        .map(|(n, bytes)| (n.clone(), read(n, bytes)))
        .collect();
    assert_eq!(plots.len(), 4 + 6 + 1);
    let mm = Nm::to_mm;
    let order = [F_CU, IN1, IN2, B_CU];
    let copper = order
        .iter()
        .enumerate()
        .map(|(i, l)| (*l, format!("copper-L{}.gbr", i + 1)));
    let rest = [
        (F_MASK, "mask-top"),
        (B_MASK, "mask-bottom"),
        (F_PASTE, "paste-top"),
        (B_PASTE, "paste-bottom"),
    ];
    for (layer, name) in copper.chain(rest.map(|(l, n)| (l, format!("{n}.gbr")))) {
        let plot = &plots[&name];
        let (front, paste) = (
            [F_CU, F_MASK, F_PASTE].contains(&layer),
            [F_PASTE, B_PASTE].contains(&layer),
        );
        let inner = [IN1, IN2].contains(&layer);
        let (mut flashes, mut regions, mut turned) = (vec![], vec![], vec![]);
        for f in b.footprints.values() {
            for pad in &f.footprint.pads {
                let through = pad.drill.is_some();
                let here = if through {
                    pad.layers.contains(&F_CU) && !paste
                } else {
                    !inner && front != f.back
                };
                if !here || (paste && !pad.layers.contains(&F_PASTE)) {
                    continue;
                }
                let at = place(pad.at, f.at, f.rot, f.back);
                let (w, h) = (mm(pad.size.x), mm(pad.size.y));
                let square = (pad.rot.0 + f.rot.0) % 90_000 == 0 && f.rot.0 % 90_000 == 0;
                let (x, y) = if (pad.rot.0 + f.rot.0) % 180_000 == 0 {
                    (w, h)
                } else {
                    (h, w)
                };
                match pad.shape {
                    PadShape::Round => flashes.push((true, format!("C {w}"), at)),
                    PadShape::Oval if square => flashes.push((true, format!("O {x} {y}"), at)),
                    PadShape::Rect if square => flashes.push((true, format!("R {x} {y}"), at)),
                    _ => turned.push(at),
                }
            }
        }
        for v in b.vias.values() {
            let rank = |l| order.iter().position(|o| *o == l);
            if rank(layer)
                .is_some_and(|i| (rank(v.from).unwrap()..=rank(v.to).unwrap()).contains(&i))
            {
                flashes.push((true, format!("C {}", mm(v.size)), v.at));
            }
        }
        let closed = |r: &Vec<Pt>| r.iter().chain(r.first()).copied().collect::<Vec<_>>();
        for q in b
            .zones
            .values()
            .flat_map(|z| z.fill.get(&layer).into_iter().flatten())
        {
            regions.push((true, closed(&q.outer)));
            regions.extend(q.holes.iter().map(|h| (false, closed(h))));
        }
        let mut draws = vec![];
        for t in b.tracks.values().filter(|t| t.layer == layer) {
            let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = &t.seg;
            draws.push((mm(t.width), *a, *b));
        }
        for d in b.drawings.values().filter(|d| d.layer == layer) {
            match &d.kind {
                DrawingKind::Poly(q) => {
                    regions.push((true, closed(&q.outer)));
                    if d.width.0 > 0 {
                        draws.extend(
                            closed(&q.outer)
                                .windows(2)
                                .map(|w| (mm(d.width), w[0], w[1])),
                        );
                    }
                }
                DrawingKind::Circle { c, r } if d.width.0 == 0 => {
                    flashes.push((true, format!("C {}", 2.0 * mm(*r)), *c))
                }
                DrawingKind::Circle { c, r } => {
                    let r = Pt { x: *r, y: Nm(0) };
                    draws.extend([(mm(d.width), *c - r, *c + r), (mm(d.width), *c + r, *c - r)]);
                }
                _ => {}
            }
        }
        assert_eq!(sorted(&plot.flashes), sorted(&flashes), "{name}");
        let ends = plot
            .draws
            .iter()
            .map(|(_, w, p)| (*w, p[0], p[p.len() - 1]));
        assert_eq!(sorted(ends), sorted(draws), "{name}");
        // Turned pads: one region around each pad centre, everything else is known point by point.
        let (known, pads): (Vec<_>, Vec<_>) =
            plot.regions.iter().partition(|r| regions.contains(r));
        assert_eq!(sorted(known), sorted(&regions), "{name}");
        assert_eq!(pads.len(), turned.len(), "{name}");
        for at in turned {
            assert_eq!(
                pads.iter().filter(|(_, r)| cc_geom::in_ring(at, r)).count(),
                1,
                "{name}"
            );
        }
    }
    let edge = &plots["edge.gbr"];
    assert_eq!(
        (edge.draws.len(), edge.flashes.len(), edge.regions.len()),
        (b.outline.len() + 2, 0, 0)
    );
    for (name, back) in [("silk-top.gbr", false), ("silk-bottom.gbr", true)] {
        let silk = &plots[name];
        assert!(!silk.draws.is_empty() && silk.draws.iter().all(|d| d.0));
        // Only openings are cleared, and each designator has ink around its place.
        assert!(silk.flashes.iter().all(|f| !f.0) && silk.regions.iter().all(|r| !r.0));
        assert!(b.footprints.values().any(|f| f.back == back));
    }
}

#[test]
fn drill_files_hold_every_hole_once() {
    let p = board();
    let b = p.board.as_ref().unwrap();
    let mut found = vec![];
    for (name, bytes) in cc_fab::gerbers(&p).unwrap() {
        if !name.ends_with(".drl") {
            continue;
        }
        let text = String::from_utf8(bytes).unwrap();
        let (head, body) = text.split_once("%\n").unwrap();
        assert!(
            head.starts_with("M48\n") && head.contains("\nMETRIC\n"),
            "{name}"
        );
        assert!(body.ends_with("M30\n"), "{name}");
        let tools: BTreeMap<&str, f64> = head
            .lines()
            .filter(|l| l.starts_with('T'))
            .map(|l| l.split_once('C').unwrap())
            .map(|(t, d)| (t, d.parse().unwrap()))
            .collect();
        let point = |s: &str| {
            let (x, y) = s.strip_prefix('X').unwrap().split_once('Y').unwrap();
            Pt::mm(x.parse().unwrap(), -y.parse::<f64>().unwrap())
        };
        let (mut tool, mut used) = (None, vec![]);
        for l in body.lines() {
            match l {
                "G90" | "G05" | "M30" => {}
                t if t.starts_with('T') => {
                    tool = Some(tools[t]);
                    used.push(t);
                }
                hole => {
                    let (a, b) = hole.split_once("G85").unwrap_or((hole, hole));
                    found.push((name.clone(), tool.unwrap(), point(a), point(b)));
                }
            }
        }
        assert_eq!(used.len(), tools.len(), "{name}: unused tool");
    }
    let mut want = vec![];
    for v in b.vias.values() {
        let blind = v.to != B_CU;
        let name = if blind {
            "drill-pth-L1-L2.drl"
        } else {
            "drill-pth.drl"
        };
        want.push((name.to_string(), v.drill.to_mm(), v.at, v.at));
    }
    for f in b.footprints.values() {
        for pad in &f.footprint.pads {
            let Some(d) = &pad.drill else { continue };
            let (w, h) = (d.size.x.0, d.size.y.0);
            let half = Pt::new((w - w.min(h)) / 2, (h - w.min(h)) / 2);
            let t = |q| place(place(q, pad.at, pad.rot, false), f.at, f.rot, f.back);
            let name = if d.plated {
                "drill-pth.drl"
            } else {
                "drill-npth.drl"
            };
            want.push((
                name.to_string(),
                Nm(w.min(h)).to_mm(),
                t(Pt::default() - half),
                t(half),
            ));
        }
    }
    assert_eq!(want.len(), 2 + 2 + 3 * 2);
    assert_eq!(sorted(found), sorted(want));
}

/// Pixels of 20 um, sampled at their centres.
const PIXEL: f64 = 20_000.0;
struct Raster {
    w: usize,
    h: usize,
    ink: Vec<bool>,
}
impl Raster {
    /// The window is the board with 1 mm around it.
    fn new(plot: &Plot, size: Pt) -> Self {
        let n = |v: Nm| ((v.0 + 2_000_000) as f64 / PIXEL) as usize;
        let (w, h) = (n(size.x), n(size.y));
        let mut r = Raster {
            w,
            h,
            ink: vec![false; w * h],
        };
        for (kind, i) in &plot.order {
            match kind {
                0 => {
                    let (dark, pen, at) = &plot.flashes[*i];
                    let v: Vec<f64> = pen[2..].split(' ').map(|n| n.parse().unwrap()).collect();
                    let (x, y) = (v[0], *v.get(1).unwrap_or(&v[0]));
                    let (hx, hy) = ((x - x.min(y)) / 2.0, (y - x.min(y)) / 2.0);
                    if pen.starts_with('R') {
                        let ring = [(-x, -y), (x, -y), (x, y), (-x, y), (-x, -y)];
                        r.fill(&ring.map(|(x, y)| *at + Pt::mm(x / 2.0, y / 2.0)), *dark);
                    } else {
                        r.line(
                            *at - Pt::mm(hx, hy),
                            *at + Pt::mm(hx, hy),
                            x.min(y) * 5e5,
                            *dark,
                        );
                    }
                }
                1 => {
                    let (dark, pen, path) = &plot.draws[*i];
                    path.windows(2)
                        .for_each(|w| r.line(w[0], w[1], pen * 5e5, *dark));
                }
                _ => r.fill(&plot.regions[*i].1, plot.regions[*i].0),
            }
        }
        r
    }
    fn pixel(v: f64) -> f64 {
        (v + 1e6) / PIXEL - 0.5
    }
    fn line(&mut self, a: Pt, b: Pt, r: f64, dark: bool) {
        let range = |a: Nm, b: Nm, n: usize| {
            let lo = Self::pixel(a.min(b).0 as f64 - r).ceil().max(0.0) as usize;
            lo..n.min((Self::pixel(a.max(b).0 as f64 + r).floor() + 1.0).max(0.0) as usize)
        };
        for y in range(a.y, b.y, self.h) {
            for x in range(a.x, b.x, self.w) {
                let at = |i: usize| ((i as f64 + 0.5) * PIXEL - 1e6) as i64;
                if cc_geom::dist_pt_seg(Pt::new(at(x), at(y)), a, b) <= r {
                    self.ink[y * self.w + x] = dark;
                }
            }
        }
    }
    /// Even-odd fill of a closed ring.
    fn fill(&mut self, ring: &[Pt], dark: bool) {
        let f = |p: Pt| (p.x.0 as f64, p.y.0 as f64);
        for y in 0..self.h {
            let v = (y as f64 + 0.5) * PIXEL - 1e6;
            let mut cuts: Vec<f64> = ring
                .windows(2)
                .map(|w| (f(w[0]), f(w[1])))
                .filter(|((_, ay), (_, by))| (*ay > v) != (*by > v))
                .map(|((ax, ay), (bx, by))| ax + (bx - ax) * (v - ay) / (by - ay))
                .collect();
            cuts.sort_by(f64::total_cmp);
            for c in cuts.chunks(2) {
                let from = Self::pixel(c[0]).ceil().max(0.0) as usize;
                let to = self.w.min((Self::pixel(c[1]).ceil()).max(0.0) as usize);
                if from < to {
                    self.ink[y * self.w + from..y * self.w + to].fill(dark);
                }
            }
        }
    }
}
/// Writes the board for KiCad into a folder of its own; `None` when kicad-cli is missing.
fn kicad(p: &Project, tag: &str, args: &[&str]) -> Option<PathBuf> {
    if !std::path::Path::new(KICAD).exists() {
        println!("SKIPPED: {KICAD} is missing, the comparison with KiCad did not run");
        return None;
    }
    let dir = std::env::temp_dir().join(format!("cc-fab-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("b.kicad_pcb"), cc_kicad::write_pcb(p).unwrap()).unwrap();
    let out = Command::new(KICAD)
        .args(args)
        .arg("b.kicad_pcb")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(dir)
}

#[test]
fn copper_mask_paste_and_edge_match_kicad() {
    let mut bare = board();
    // The pour hides the pads and tracks of its layer; without it their shapes are compared too.
    bare.board.as_mut().unwrap().zones.clear();
    match_kicad(&sample(), "sample");
    match_kicad(&board(), "all");
    match_kicad(&bare, "bare");
}
fn match_kicad(p: &Project, tag: &str) {
    let layers = "F.Cu,In1.Cu,In2.Cu,B.Cu,F.Mask,B.Mask,F.Paste,B.Paste,Edge.Cuts,B.SilkS";
    let args = [
        "pcb",
        "export",
        "gerbers",
        "--no-protel-ext",
        "--disable-aperture-macros",
        "-l",
        layers,
        "-o",
        ".",
    ];
    let Some(dir) = kicad(p, tag, &args) else {
        return;
    };
    let ours: BTreeMap<String, Vec<u8>> = cc_fab::gerbers(p).unwrap().into_iter().collect();
    let size = Pt::mm(40.0, 30.0);
    let mut bad = vec![];
    for (our, their) in [
        ("copper-L1", "F_Cu"),
        ("copper-L2", "In1_Cu"),
        ("copper-L3", "In2_Cu"),
        (
            if tag == "sample" {
                "copper-L2"
            } else {
                "copper-L4"
            },
            "B_Cu",
        ),
        ("mask-top", "F_Mask"),
        ("mask-bottom", "B_Mask"),
        ("paste-top", "F_Paste"),
        ("paste-bottom", "B_Paste"),
        ("edge", "Edge_Cuts"),
    ] {
        let name = format!("{our}.gbr");
        // The sample has two copper layers.
        if !ours.contains_key(&name) || (tag == "sample" && their.starts_with("In")) {
            continue;
        }
        let a = Raster::new(&read(&name, &ours[&name]), size);
        let file = std::fs::read(dir.join(format!("b-{their}.gbr"))).unwrap();
        let b = Raster::new(&read(their, &file), size);
        let count = |r: &Raster| r.ink.iter().filter(|i| **i).count();
        assert!(tag == "sample" || count(&a) > 0, "{our}: empty");
        // Pixels that differ, not the difference of the sums: a moved shape must not cancel out.
        let differ = a.ink.iter().zip(&b.ink).filter(|(a, b)| a != b).count();
        let share = differ as f64 * PIXEL * PIXEL / (size.x.0 as f64 * size.y.0 as f64);
        println!(
            "{tag} {our}: ours {}, KiCad {}, differ {:.4} %",
            count(&a),
            count(&b),
            share * 100.0
        );
        if share >= 0.001 {
            bad.push(our);
        }
    }
    if tag == "bare" {
        // The fonts differ, so only the places of the designators on the turned back parts are compared.
        let file = std::fs::read(dir.join("b-B_Silkscreen.gbr")).unwrap();
        let ends = |plot: Plot| {
            let pts = || plot.draws.iter().flat_map(|d| &d.2);
            let (x, y) = (|p: &Pt| p.x.to_mm(), |p: &Pt| p.y.to_mm());
            let low = |f: fn(&Pt) -> f64| pts().map(f).fold(f64::MAX, f64::min);
            let high = |f: fn(&Pt) -> f64| pts().map(f).fold(f64::MIN, f64::max);
            [low(x), high(x), low(y), high(y)]
        };
        let (a, b) = (
            ends(read("silk", &ours["silk-bottom.gbr"])),
            ends(read("silk", &file)),
        );
        println!("back silkscreen: ours {a:?}, KiCad {b:?}");
        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.3));
    }
    std::fs::remove_dir_all(dir).unwrap();
    assert!(bad.is_empty(), "{bad:?}");
}
#[test]
fn kicad_reports_no_silkscreen_problem_on_the_sample() {
    let args = [
        "pcb",
        "drc",
        "--severity-all",
        "--format",
        "json",
        "-o",
        "drc.json",
    ];
    let Some(dir) = kicad(&sample(), "drc", &args) else {
        return;
    };
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("drc.json")).unwrap()).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let all = report["violations"].as_array().unwrap();
    let kinds: Vec<&str> = all.iter().filter_map(|v| v["type"].as_str()).collect();
    println!("{kinds:?}");
    assert!(!kinds.iter().any(|k| k.starts_with("silk")), "{all:#?}");
    assert_eq!(
        report["unconnected_items"].as_array().map(Vec::len),
        Some(0)
    );
}
