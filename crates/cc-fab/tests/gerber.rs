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
            not_fitted: false,
            value: String::new(),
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
        finish: ViaFinish {
            front: Some(Cover::Open),
            ..Default::default()
        },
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
            let open = b.via(v).open;
            if layer == F_MASK && open[0] || layer == B_MASK && open[1] {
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
    // Openings without copper, larger and smaller than their pad, on both sides.
    let b = bare.board.as_mut().unwrap();
    let mut f = b.footprints.values().next().unwrap().clone();
    let star = PadShape::Polygon(
        [
            (-1.0, -1.0),
            (1.0, -1.0),
            (0.2, 0.0),
            (1.0, 1.0),
            (-1.0, 1.0),
        ]
        .map(|(x, y)| Pt::mm(x, y))
        .into(),
    );
    let shapes = [
        PadShape::Rect,
        PadShape::Oval,
        PadShape::RoundRect {
            radius: Nm(300_000),
        },
        star,
    ];
    f.footprint.pads = (0..8)
        .map(|i| Pad {
            number: String::new(),
            at: Pt::mm(3.0 * f64::from(i % 4), 3.0 * f64::from(i / 4)),
            rot: Angle(20_000 * i),
            size: Pt::mm(2.0, 1.4),
            shape: shapes[i as usize % 4].clone(),
            drill: None,
            layers: vec![F_MASK, F_PASTE],
            margin: PadMargin {
                mask: Nm(if i < 4 { 200_000 } else { -150_000 }),
                paste: Nm(-100_000),
                paste_ratio: if i < 4 { 0.0 } else { -0.05 },
            },
        })
        .collect();
    f.footprint.drawings.clear();
    b.footprints.clear();
    for (i, back) in [(1, false), (2, true)] {
        let at = Pt::mm(8.0 + 14.0 * i as f64 - 14.0, 12.0);
        let new = Placed {
            at,
            back,
            rot: Angle(0),
            ..f.clone()
        };
        b.footprints.insert(FootprintId(i), new);
    }
    match_kicad(&bare, "openings");
}
/// Place, angle and side of every part are those of KiCad's own list, on the board and on a panel.
#[test]
fn the_position_list_is_that_of_kicad() {
    let mut p = sample();
    let b = p.board.as_mut().unwrap();
    for (i, f) in b.footprints.values_mut().enumerate() {
        f.back = i % 2 == 1;
        f.rot = Angle([0, 0, 30_000, 270_000, 135_000][i % 5]);
    }
    let q = with_panel(p.clone(), Panel::default());
    let (_, files) = cc_fab::panel_files(&q).unwrap();
    let list = files.into_iter().find(|f| f.0.contains("pick-and-place"));
    let list = String::from_utf8(list.unwrap().1).unwrap();
    let whole = Project {
        board: Some(cc_fab::panel_board(&q).unwrap()),
        ..p.clone()
    };
    for (tag, p, ours) in [
        ("pos", &p, cc_fab::pick_place_csv(&p)),
        ("pos-panel", &whole, list),
    ] {
        let args = [
            "pcb", "export", "pos", "--format", "csv", "--units", "mm", "-o", "p.csv",
        ];
        // Name, x, y, angle and side of a line; the columns are the same but for the side's names.
        let rows = |text: &str| -> Vec<(String, [i64; 3], bool)> {
            let mut out: Vec<_> = text
                .lines()
                .skip(1)
                .map(|l| {
                    let w: Vec<&str> = l.rsplitn(5, ',').collect();
                    let n =
                        |i: usize, unit: f64| (w[i].parse::<f64>().unwrap() * unit).round() as i64;
                    let name = l.split(',').next().unwrap().trim_matches('"');
                    let angle = n(1, 1000.0).rem_euclid(360_000);
                    (
                        name.to_owned(),
                        [n(3, 1000.0), n(2, 1000.0), angle],
                        w[0].trim() == "bottom",
                    )
                })
                .collect();
            out.sort();
            out
        };
        let ours = rows(&ours);
        assert!(ours.iter().any(|r| r.2) && ours.iter().any(|r| !r.2));
        let Some(dir) = kicad(p, tag, &args) else {
            return;
        };
        let theirs = std::fs::read_to_string(dir.join("p.csv")).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(ours, rows(&theirs), "{tag}");
    }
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

/// The files of a panel, read back, next to those of the single board: every item once per copy, and only what the
/// panel itself adds beside them.
fn panel_repeats_the_board(p: &Project) -> cc_fab::Plan {
    let (plan, files) = cc_fab::panel_files(p).unwrap();
    let files: BTreeMap<String, Vec<u8>> = files.into_iter().collect();
    let q = p.panel.unwrap();
    let edge: Vec<Pt> = plan.boards[0].clone();
    let single: BTreeMap<String, Vec<u8>> = cc_fab::gerbers(p).unwrap().into_iter().collect();
    // Copies by what the parameters say, not by what the code under test found.
    let low = |r: &[Pt]| Pt {
        x: r.iter().map(|p| p.x).min().unwrap(),
        y: r.iter().map(|p| p.y).min().unwrap(),
    };
    let high = |r: &[Pt]| Pt {
        x: r.iter().map(|p| p.x).max().unwrap(),
        y: r.iter().map(|p| p.y).max().unwrap(),
    };
    let size = high(&edge) - low(&edge);
    let outline = read("edge", &single["edge.gbr"]);
    let own: Vec<Pt> = outline.draws.iter().flat_map(|d| d.2.clone()).collect();
    let (lo, hi) = (low(&own), high(&own));
    let near = |a: Pt, b: Pt| cc_geom::dist(a, b) < 2000.0;
    assert!(near(hi - lo, size), "{size:?}");
    let left = if q.rails.left.0 > 0 {
        q.rails.left + q.gap
    } else {
        Nm(0)
    };
    let bottom = if q.rails.bottom.0 > 0 {
        q.rails.bottom + q.gap
    } else {
        Nm(0)
    };
    let mut spots = vec![];
    for r in 0..q.rows {
        for c in 0..q.columns {
            let x = left + Nm(i64::from(c) * (size.x + q.gap).0);
            let y = Nm(0) - bottom - Nm(i64::from(q.rows - r) * (size.y + q.gap).0) + q.gap;
            spots.push((q.turn && (r + c) % 2 == 1, Pt { x, y }));
        }
    }
    let (corner, far) = (plan.boards[0][0], low(&edge));
    assert!(near(far, spots[0].1), "{corner:?} {far:?} {:?}", spots[0]);
    // The exact edge of the model; circles are drawn by the plots in chords.
    let first = p.board.as_ref().unwrap();
    let mut model: Vec<Pt> = vec![];
    for d in &first.outline {
        match &d.kind {
            DrawingKind::Seg(s) => model.extend(flatten(s)),
            DrawingKind::Circle { c, r } => {
                model.extend([*c - Pt { x: *r, y: *r }, *c + Pt { x: *r, y: *r }])
            }
            DrawingKind::Poly(q) => model.extend(&q.outer),
            DrawingKind::Text { .. } => {}
        }
    }
    let (lo, hi) = (low(&model), high(&model));
    let to = |(turned, at): &(bool, Pt), q: Pt| if *turned { *at + hi - q } else { *at + q - lo };
    for (name, bytes) in &single {
        if name == "edge.gbr" {
            continue;
        }
        let made = &files[&format!("gerber/{name}")];
        if name.ends_with(".drl") {
            let (one, all) = (holes_in(bytes), holes_in(made));
            let mut want: Vec<_> = spots
                .iter()
                .flat_map(|s| one.iter().map(|(d, a, b)| (*d, to(s, *a), to(s, *b))))
                .collect();
            if name == "drill-npth.drl" {
                want.extend(plan.holes.iter().map(|(c, d)| (d.0, *c, *c)));
            }
            assert_eq!(sorted(all), sorted(want), "{name}");
            continue;
        }
        let (one, all) = (read(name, bytes), read(name, made));
        let mut flashes: Vec<_> = spots
            .iter()
            .flat_map(|s| {
                one.flashes
                    .iter()
                    .map(|(d, a, q)| (*d, a.clone(), to(s, *q)))
            })
            .collect();
        let extra = match name.as_str() {
            n if n.starts_with("copper-L1.") || n == last_copper(&single) => Some("C 1"),
            "mask-top.gbr" | "mask-bottom.gbr" => Some("C 2"),
            _ => None,
        };
        flashes.extend(
            extra
                .iter()
                .flat_map(|e| plan.fiducials.iter().map(|c| (true, e.to_string(), *c))),
        );
        assert_eq!(sorted(&all.flashes), sorted(&flashes), "{name}");
        let want = spots.iter().flat_map(|s| {
            one.regions
                .iter()
                .map(|(d, r)| (*d, r.iter().map(|q| to(s, *q)).collect::<Vec<_>>()))
        });
        assert_eq!(sorted(&all.regions), sorted(want), "{name}");
        // The middle of an arc is rounded by the reader; its ends are exact.
        let ends = |d: &(bool, f64, Vec<Pt>)| (d.0, d.1, d.2[0], d.2[d.2.len() - 1]);
        let want: Vec<_> = spots
            .iter()
            .flat_map(|s| {
                one.draws
                    .iter()
                    .map(ends)
                    .map(|(d, w, a, b)| (d, w, to(s, a), to(s, b)))
            })
            .collect();
        let got = sorted(all.draws.iter().map(ends));
        if name == "silk-top.gbr" && plan.text.is_some() {
            let got: std::collections::BTreeSet<_> = got.into_iter().collect();
            assert!(sorted(want).iter().all(|w| got.contains(w)), "{name}");
        } else {
            assert_eq!(got, sorted(want), "{name}");
        }
    }
    let places = String::from_utf8(files["assembly/pick-and-place-panel.csv"].clone()).unwrap();
    let lines = cc_fab::pick_place_csv(p).lines().count() - 1;
    assert_eq!(places.lines().count() - 1, lines * spots.len());
    assert!(files["docs/panel.pdf"].starts_with(b"%PDF"));
    // One piece, with every board in it.
    let cut = read("edge", &files["gerber/edge.gbr"]);
    assert!(!cut.draws.is_empty());
    let all: Vec<Pt> = cut.draws.iter().flat_map(|d| d.2.clone()).collect();
    assert_eq!(
        (low(&all), high(&all)),
        (
            Pt::new(0, -plan.size.y.0),
            Pt {
                x: plan.size.x,
                y: Nm(0)
            }
        )
    );
    plan
}
fn last_copper(files: &BTreeMap<String, Vec<u8>>) -> &str {
    files.keys().rfind(|n| n.starts_with("copper-")).unwrap()
}
/// Diameter and both ends of every hole.
fn holes_in(bytes: &[u8]) -> Vec<(i64, Pt, Pt)> {
    let text = std::str::from_utf8(bytes).unwrap();
    let nm = |s: &str| (s.parse::<f64>().unwrap() * 1e6).round() as i64;
    let point = |s: &str| {
        let (x, y) = s.strip_prefix('X').unwrap().split_once('Y').unwrap();
        Pt::new(nm(x), -nm(y))
    };
    let (mut tools, mut tool, mut out) = (BTreeMap::new(), 0, vec![]);
    for l in text.lines() {
        if let Some((t, d)) = l.split_once('C').filter(|_| l.starts_with('T')) {
            tools.insert(t, nm(d));
        } else if l.starts_with('T') {
            tool = tools[l];
        } else if l.starts_with('X') {
            let (a, b) = l.split_once("G85").unwrap_or((l, l));
            out.push((tool, point(a), point(b)));
        }
    }
    out
}
fn with_panel(mut p: Project, panel: Panel) -> Project {
    p.info.insert("revision".into(), "B".into());
    p.panel = Some(panel);
    p
}
#[test]
fn a_panel_is_the_board_repeated() {
    let tabs = Panel {
        columns: 3,
        turn: true,
        ..Default::default()
    };
    let score = Panel {
        separation: Separation::VScore,
        gap: Nm(0),
        rails: Rails {
            left: Nm::mm(6.0),
            right: Nm::mm(7.0),
            ..Default::default()
        },
        ..Default::default()
    };
    for (p, tag) in [(sample(), "sample"), (board(), "all")] {
        for q in [tabs, score] {
            let plan = panel_repeats_the_board(&with_panel(p.clone(), q));
            println!(
                "{tag}: {:?} {:?}",
                plan.size,
                plan.findings.iter().map(|f| &f.message).collect::<Vec<_>>()
            );
        }
    }
    let (plan, files) = cc_fab::panel_files(&with_panel(sample(), score)).unwrap();
    // Every line runs across the whole panel, on the edges of the boards: 3 down and 3 across.
    let file = &files
        .iter()
        .find(|f| f.0 == "gerber/v-score.gbr")
        .unwrap()
        .1;
    assert!(String::from_utf8_lossy(file).contains("%TF.FileFunction,Vcut*%"));
    let lines = read("v-score", file);
    assert_eq!(lines.draws.len(), 6);
    let long = |d: &(bool, f64, Vec<Pt>)| cc_geom::dist(d.2[0], d.2[1]) as i64;
    assert!(
        lines
            .draws
            .iter()
            .all(|d| [plan.size.x.0, plan.size.y.0].contains(&long(d)))
    );
}
/// The sample on a round board with a square cut-out.
fn round_board() -> Project {
    let mut p = sample();
    let b = p.board.as_mut().unwrap();
    let c = Pt::mm(20.0, 15.0);
    b.outline = vec![Drawing {
        layer: EDGE,
        width: Nm(100_000),
        kind: DrawingKind::Circle { c, r: Nm::mm(26.0) },
    }];
    let hole = [(18.0, -6.0), (22.0, -6.0), (22.0, -3.0), (18.0, -3.0)].map(|(x, y)| Pt::mm(x, y));
    let kind = DrawingKind::Poly(Poly {
        outer: hole.into(),
        holes: vec![],
    });
    b.drawings.insert(
        ShapeId(77),
        Drawing {
            layer: EDGE,
            width: Nm(0),
            kind,
        },
    );
    p
}
#[test]
fn round_boards_hang_in_their_tabs() {
    let one = Tabs {
        count: 1,
        ..Default::default()
    };
    let two = panel_repeats_the_board(&with_panel(round_board(), Panel::default()));
    assert_eq!(
        (two.errors().count(), two.tabs),
        (0, 16),
        "{:?}",
        two.findings
    );
    let p = with_panel(
        round_board(),
        Panel {
            turn: true,
            tabs: one,
            ..Default::default()
        },
    );
    let plan = panel_repeats_the_board(&p);
    assert_eq!(plan.errors().count(), 0, "{:?}", plan.findings);
    // One between each two neighbours, and one to each rail.
    assert_eq!(plan.tabs, 2 + 2 + 4);
    assert_eq!(plan.material.len(), 1);
    // The holes follow the round edge.
    let c = Pt::new(
        plan.board.x.0 / 2,
        -(plan.panel.rails.bottom + plan.panel.gap).0 - plan.board.y.0 / 2,
    );
    let on = plan
        .holes
        .iter()
        .filter(|(q, _)| (cc_geom::dist(*q, c) - 26e6).abs() < 2e3);
    assert_eq!(on.count(), 3 * 5);
    let q = Panel {
        separation: Separation::VScore,
        gap: Nm(0),
        ..Default::default()
    };
    assert!(
        cc_fab::panel_plan(&with_panel(p, q))
            .unwrap_err()
            .contains("straight sides")
    );
}
#[test]
fn tabs_keep_clear_of_parts_that_hang_over() {
    let mut p = sample();
    // On the lower edge, in the middle, 1.5 mm over it.
    let b = p.board.as_mut().unwrap();
    let pad = |n: &str, x: f64| Pad {
        number: n.into(),
        at: Pt::mm(x, -2.0),
        rot: Angle(0),
        size: Pt::mm(1.0, 3.0),
        shape: PadShape::Rect,
        drill: None,
        layers: vec![F_CU],
        margin: Default::default(),
    };
    let f = b.footprints.values().next().unwrap().clone();
    let jack = |w: f64, up: f64| Placed {
        designator: "J9".into(),
        symbol: None,
        nets: BTreeMap::new(),
        rot: Angle(0),
        back: false,
        at: Pt::mm(20.0, up),
        footprint: Footprint {
            pads: vec![pad("1", -w), pad("2", w)],
            // The body is what hangs over, not the copper.
            drawings: vec![Drawing {
                layer: F_SILK,
                width: Nm(0),
                kind: DrawingKind::Seg(Seg::Line {
                    a: Pt::mm(-w - 0.5, -3.5),
                    b: Pt::mm(w + 0.5, 1.5),
                }),
            }],
            ..Default::default()
        },
        ..f.clone()
    };
    let bottom = b
        .outline
        .iter()
        .flat_map(|d| match &d.kind {
            DrawingKind::Seg(s) => flatten(s),
            DrawingKind::Poly(q) => q.outer.clone(),
            _ => vec![],
        })
        .map(|p| p.y.to_mm())
        .fold(f64::MIN, f64::max);
    let mut place = |f: Placed| {
        p.board
            .as_mut()
            .unwrap()
            .footprints
            .insert(FootprintId(99), f);
        p.clone()
    };
    let small = place(jack(4.0, bottom));
    let plan = cc_fab::panel_plan(&with_panel(small.clone(), Panel::default())).unwrap();
    assert_eq!(plan.errors().count(), 0, "{:?}", plan.findings);
    assert_eq!(plan.tabs, 2 * (2 + 2 + 4));
    // A groove cannot run under it.
    let q = Panel {
        separation: Separation::VScore,
        gap: Nm(0),
        ..Default::default()
    };
    let plan = cc_fab::panel_plan(&with_panel(small.clone(), q)).unwrap();
    assert!(
        plan.errors().any(|f| f
            .message
            .contains("J9 reaches 1.5 mm over the V-score on the bottom")),
        "{:?}",
        plan.findings
    );
    assert_eq!(
        cc_fab::panel_default(&small).unwrap().separation,
        Separation::Tabs
    );
    // Nor does it fit into a gap that is narrower than it.
    let plan = cc_fab::panel_plan(&with_panel(
        small,
        Panel {
            gap: Nm::mm(1.2),
            ..Default::default()
        },
    ))
    .unwrap();
    assert!(
        plan.errors().any(|f| f
            .message
            .contains("J9 hangs 1.5 mm over the edge and meets")),
        "{:?}",
        plan.findings
    );
    // One that takes the whole side leaves no room.
    let wide = place(jack(19.0, bottom));
    let plan = cc_fab::panel_plan(&with_panel(wide, Panel::default())).unwrap();
    assert!(
        plan.findings
            .iter()
            .any(|f| f.message.contains("no room") && f.message.contains("J9")),
        "{:?}",
        plan.findings
    );
}
#[test]
fn the_arrangement_follows_the_largest_panel() {
    let p = sample();
    let q = cc_fab::panel_default(&p).unwrap();
    assert_eq!(q.separation, Separation::VScore);
    let (a, b) = (
        cc_fab::panel_auto(&p, q, Pt::mm(100.0, 100.0)).unwrap(),
        cc_fab::panel_auto(&p, q, Pt::mm(130.0, 60.0)).unwrap(),
    );
    // 40 x 30 mm boards with two rails of 5 mm.
    assert_eq!((a.columns, a.rows), (2, 3));
    // The panel is turned: across, only three would fit.
    assert_eq!((b.columns, b.rows), (1, 4));
    let plan = cc_fab::panel_plan(&with_panel(p.clone(), a)).unwrap();
    assert!((plan.used - 0.9).abs() < 1e-6, "{}", plan.used);
    assert!(
        cc_fab::panel_auto(&p, q, Pt::mm(30.0, 30.0))
            .unwrap_err()
            .contains("not even one")
    );
    let small = Panel {
        limit: Some(Pt::mm(50.0, 50.0)),
        rails: Rails {
            top: Nm::mm(3.0),
            ..Default::default()
        },
        ..q
    };
    let plan = cc_fab::panel_plan(&with_panel(p, small)).unwrap();
    for text in [
        "larger than 50 mm x 50 mm",
        "top rail is too narrow for holes",
    ] {
        assert!(
            plan.errors().any(|f| f.message.contains(text)),
            "{:?}",
            plan.findings
        );
    }
}
#[test]
fn copper_and_parts_beside_a_cut_are_named() {
    let mut p = sample();
    let b = p.board.as_mut().unwrap();
    let own: Vec<Pt> = b
        .outline
        .iter()
        .flat_map(|d| match &d.kind {
            DrawingKind::Seg(s) => flatten(s),
            DrawingKind::Poly(q) => q.outer.clone(),
            _ => vec![],
        })
        .collect();
    let y = own.iter().map(|p| p.y).max().unwrap();
    let x = |f: fn(Nm, Nm) -> Nm| own.iter().map(|p| p.x).reduce(f).unwrap();
    // The whole lower side, its copper 0.15 mm from the edge.
    let at = |x: Nm| Pt {
        x,
        y: y - Nm::mm(0.25),
    };
    let seg = Seg::Line {
        a: at(x(Nm::min) + Nm::mm(1.0)),
        b: at(x(Nm::max) - Nm::mm(1.0)),
    };
    let track = Track {
        net: Some(NetName("VCC".into())),
        layer: F_CU,
        width: Nm::mm(0.2),
        seg,
        locked: false,
    };
    b.tracks.insert(TrackId(5), track);
    let said = |q: Panel| -> Vec<(Severity, String)> {
        let plan = cc_fab::panel_plan(&with_panel(p.clone(), q)).unwrap();
        plan.findings
            .into_iter()
            .map(|f| (f.severity, f.message))
            .collect()
    };
    let score = said(Panel {
        separation: Separation::VScore,
        gap: Nm(0),
        ..Default::default()
    });
    let text = "A track of VCC is 0.15 mm from the V-score on the bottom side; it needs 0.4 mm";
    assert!(score.contains(&(Severity::Error, text.into())), "{score:?}");
    // The holes of the tabs move out of the board, and that leaves just the 0.15 mm.
    let tabs = said(Panel::default());
    let text =
        "A track of VCC is 0.15 mm from the holes of a tab on the bottom side; it needs 0.2 mm";
    assert!(tabs.contains(&(Severity::Warning, text.into())), "{tabs:?}");
}
/// A bare board with this outline and one M3 hole.
fn blank(outline: &[(f64, f64)], cut: &[(f64, f64)], hole: Option<(f64, f64)>) -> Project {
    let mut p = sample();
    let b = p.board.as_mut().unwrap();
    (b.tracks, b.vias, b.zones) = Default::default();
    let mut f = b.footprints.values().next().unwrap().clone();
    b.footprints.clear();
    b.drawings.clear();
    let ring = |r: &[(f64, f64)]| Drawing {
        layer: EDGE,
        width: Nm(0),
        kind: DrawingKind::Poly(Poly {
            outer: r.iter().map(|(x, y)| Pt::mm(*x, *y)).collect(),
            holes: vec![],
        }),
    };
    b.outline = vec![ring(outline)];
    if !cut.is_empty() {
        b.outline.push(ring(cut));
    }
    if let Some((x, y)) = hole {
        let size = Pt::mm(3.2, 3.2);
        (f.symbol, f.at, f.rot, f.back) = (None, Pt::mm(x, y), Angle(0), false);
        f.designator = "H1".into();
        f.nets.clear();
        f.footprint.drawings.clear();
        f.footprint.pads = vec![Pad {
            number: String::new(),
            at: Pt::default(),
            rot: Angle(0),
            size,
            shape: PadShape::Round,
            drill: Some(Drill {
                size,
                plated: false,
            }),
            layers: vec![F_MASK, B_MASK],
            margin: Default::default(),
        }];
        b.footprints.insert(FootprintId(1), f);
    }
    p
}
fn box_of(w: f64, h: f64) -> [(f64, f64); 4] {
    [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]
}
fn scored() -> Panel {
    Panel {
        separation: Separation::VScore,
        gap: Nm(0),
        ..Default::default()
    }
}
fn said(plan: &cc_fab::Plan, severity: Severity, text: &str) -> bool {
    let mut all = plan.findings.iter();
    all.any(|f| f.severity == severity && f.message.contains(text))
}
#[test]
fn what_lies_beside_the_board_is_not_on_the_next_one() {
    let mut p = blank(&box_of(60.0, 30.0), &[], Some((30.0, 15.0)));
    let line = |a: (f64, f64), b: (f64, f64)| {
        DrawingKind::Seg(Seg::Line {
            a: Pt::mm(a.0, a.1),
            b: Pt::mm(b.0, b.1),
        })
    };
    let beside = line((64.0, 10.0), (80.0, 10.0));
    let across = line((50.0, 20.0), (80.0, 20.0));
    let b = p.board.as_mut().unwrap();
    let mut n = 0;
    for layer in [F_CU, F_MASK, F_SILK, F_PASTE] {
        for kind in [beside.clone(), across.clone()] {
            n += 1;
            let width = Nm(500_000);
            b.drawings
                .insert(ShapeId(n), Drawing { layer, width, kind });
        }
    }
    // A part, a track and a via that wait beside the board.
    let mut f = b.footprints[&FootprintId(1)].clone();
    f.at = Pt::mm(75.0, 5.0);
    f.designator = "H2".into();
    b.footprints.insert(FootprintId(2), f);
    let net = Some(NetName("VCC".into()));
    let seg = Seg::Line {
        a: Pt::mm(70.0, 25.0),
        b: Pt::mm(75.0, 25.0),
    };
    b.tracks.insert(
        TrackId(1),
        Track {
            net: net.clone(),
            layer: B_CU,
            width: Nm(200_000),
            seg,
            locked: false,
        },
    );
    b.vias.insert(
        ViaId(1),
        Via {
            net,
            at: Pt::mm(70.0, 25.0),
            size: Nm(600_000),
            drill: Nm(300_000),
            from: F_CU,
            to: B_CU,
            locked: false,
            finish: Default::default(),
        },
    );
    for panel in [
        Panel {
            turn: true,
            ..scored()
        },
        Panel::default(),
    ] {
        let (plan, files) = cc_fab::panel_files(&with_panel(p.clone(), panel)).unwrap();
        for text in [
            "A drawing on copper lies outside",
            "A drawing on copper reaches over",
            "H2 lies outside",
            "A track of VCC lies outside",
            "A via of VCC lies outside",
        ] {
            assert!(
                said(&plan, Severity::Error, text),
                "{text}: {:?}",
                plan.findings
            );
        }
        assert!(said(&plan, Severity::Info, "Drawings outside the outline"));
        let file = |n: &str| {
            &files
                .iter()
                .find(|f| f.0 == format!("gerber/{n}"))
                .unwrap()
                .1
        };
        for name in [
            "copper-L1.gbr",
            "mask-top.gbr",
            "silk-top.gbr",
            "paste-top.gbr",
        ] {
            let plot = read(name, file(name));
            // Every line across the edge is one shape that ends on it, 10 mm long.
            assert_eq!(plot.regions.len(), 4, "{name}");
            for (_, r) in &plot.regions {
                let on = |b: &Vec<Pt>| {
                    r.iter().all(|q| {
                        let (x, y) = (b.iter().map(|p| p.x), b.iter().map(|p| p.y));
                        (x.clone().min() <= Some(q.x) && Some(q.x) <= x.max())
                            && (y.clone().min() <= Some(q.y) && Some(q.y) <= y.max())
                    })
                };
                assert!(plan.boards.iter().any(on), "{name}: {r:?}");
                let x = || r.iter().map(|q| q.x);
                assert_eq!(x().max().unwrap() - x().min().unwrap(), Nm(10_250_000));
            }
            if name.starts_with("paste") || name.starts_with("copper") {
                assert!(plot.draws.is_empty(), "{name}");
            }
        }
        let big = holes_in(file("drill-npth.drl"))
            .iter()
            .filter(|h| h.0 == 3_200_000)
            .count();
        assert_eq!((big, holes_in(file("drill-pth.drl")).len()), (4, 0));
        let places = &files
            .iter()
            .find(|f| f.0.contains("pick-and-place"))
            .unwrap()
            .1;
        assert_eq!(String::from_utf8_lossy(places).lines().count(), 1);
    }
}
#[test]
fn tabs_and_grooves_keep_away_from_holes_and_cutouts() {
    // 0.15 mm from the edge, where the middle of the first tab would be.
    let hole = blank(&box_of(60.0, 30.0), &[], Some((15.0, 1.75)));
    let plan = cc_fab::panel_plan(&with_panel(hole.clone(), scored())).unwrap();
    let text = "The hole of H1 is 0.15 mm from the V-score on the top side";
    assert!(said(&plan, Severity::Error, text), "{:?}", plan.findings);
    let plan = cc_fab::panel_plan(&with_panel(hole, Panel::default())).unwrap();
    assert!(plan.findings.is_empty(), "{:?}", plan.findings);
    let mounts = || plan.boards.iter().map(|b| b[0] + Pt::mm(15.0, 1.75));
    let bites = plan.holes.iter().filter(|h| h.1 < Nm::mm(1.0));
    let near =
        bites.flat_map(|h| mounts().map(|m| cc_geom::dist(m, h.0) - 1.6e6 - h.1.0 as f64 / 2.0));
    let near = near.fold(f64::MAX, f64::min);
    assert!(near >= 1e6 - 1.0, "{near}");
    // A slot along the whole side leaves no place for a tab; its holes reach 0.25 mm into the board.
    let cut = [(1.0, 0.4), (59.0, 0.4), (59.0, 4.0), (1.0, 4.0)];
    let slot = blank(&box_of(60.0, 30.0), &cut, None);
    for (panel, text) in [
        (scored(), "0.4 mm from the V-score"),
        (Panel::default(), "0.15 mm from a tab"),
    ] {
        let plan = cc_fab::panel_plan(&with_panel(slot.clone(), panel)).unwrap();
        let text = format!("A cut-out is {text} on the top side");
        assert!(said(&plan, Severity::Error, &text), "{:?}", plan.findings);
    }
}
#[test]
fn no_slot_beside_a_tab_is_too_narrow_for_the_router() {
    // The wall of the inner corner is where the search from the middle would put a tab right beside it.
    for x in [11.7, 12.0, 14.0, 20.0, 27.0, 27.3, 27.5, 27.8, 30.0] {
        let l = [
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 12.0),
            (x, 12.0),
            (x, 30.0),
            (0.0, 30.0),
        ];
        for turn in [false, true] {
            let panel = Panel {
                turn,
                ..Default::default()
            };
            let plan = cc_fab::panel_plan(&with_panel(blank(&l, &[], None), panel)).unwrap();
            // What a tool of 0.9 mm cannot reach, apart from the rounding of the corners.
            let grown = cc_geom::ops::offset(&plan.material, Nm::mm(0.45));
            let closed = cc_geom::ops::offset(&grown, Nm::mm(-0.45));
            let missed = cc_geom::ops::difference(&closed, &plan.material);
            let size = |q: &Poly| {
                let next = q.outer.iter().cycle().skip(1);
                let all = q.outer.iter().zip(next);
                all.map(|(a, b)| cc_geom::cross(Pt::default(), *a, *b))
                    .sum::<i128>()
                    .abs() as f64
                    / 2e12
            };
            let worst = missed.iter().map(size).fold(0.0, f64::max);
            assert!(worst < 0.1, "{x} {turn}: {worst} mm²");
            assert_eq!(plan.errors().count(), 0, "{:?}", plan.findings);
        }
    }
}
