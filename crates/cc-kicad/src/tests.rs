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
        (b.prefix.as_str(), b.fields["value"].as_str()),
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
/// Files below a folder of the installed KiCad; empty with a note when it is missing.
fn installed(folder: &str, extension: &str) -> Vec<std::path::PathBuf> {
    let mut open = vec![std::path::PathBuf::from(format!("{SHARE}/{folder}"))];
    let mut out = Vec::new();
    while let Some(dir) = open.pop() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            if path.extension().is_some_and(|x| x == extension) {
                out.push(path);
            } else if path.is_dir() {
                open.push(path);
            }
        }
    }
    out.sort();
    if cfg!(debug_assertions) {
        // Unoptimized, everything takes a minute; `cargo test --release` reads all of it.
        out = out.into_iter().step_by(10).collect();
    }
    if out.is_empty() {
        eprintln!("skipped: no KiCad {folder} installed");
    }
    out
}
/// Runs `check` on every file, on all cores, and collects what it reports.
fn each<T: Send>(
    files: &[std::path::PathBuf],
    check: impl Fn(&str, &str) -> Vec<T> + Sync,
) -> Vec<T> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut out = Vec::new();
        while let Some(f) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let name = f.file_stem().unwrap().to_string_lossy();
            out.extend(check(&name, &std::fs::read_to_string(f).unwrap()));
        }
        out
    };
    std::thread::scope(|s| {
        let all: Vec<_> = (0..8).map(|_| s.spawn(work)).collect();
        all.into_iter().flat_map(|t| t.join().unwrap()).collect()
    })
}
#[test]
fn every_installed_symbol_is_read() {
    let files = installed("symbols", "kicad_sym");
    let count = std::sync::atomic::AtomicUsize::new(0);
    let bad = each(&files, |lib, s| {
        let (heads, mut bad) = symbol_headers(s).unwrap();
        let parts = match parse_symbols(s) {
            Ok(p) => p,
            Err(e) => {
                bad.push(format!("{lib}: {e}"));
                return bad;
            }
        };
        count.fetch_add(parts.len(), std::sync::atomic::Ordering::Relaxed);
        for (h, p) in heads.iter().zip(&parts) {
            let numbers: BTreeSet<_> = p.pins.iter().map(|p| &p.number).collect();
            let mut say = |why: &str| bad.push(format!("{lib}:{}: {why}", h.name));
            if numbers.len() != p.pins.len() || numbers.len() != h.pins as usize {
                say("pin numbers");
            }
            if numbers.iter().any(|n| n.trim().is_empty()) {
                say("a pin without a number");
            }
            if p.drawings.is_empty() && !p.pins.is_empty() {
                say("nothing to draw");
            }
            if p.pins.iter().any(|p| p.at.x.0 % 10_000 != 0) {
                say("pin off the grid");
            }
            if h.name.contains("GND") && lib == "power" && (p.prefix != "#PWR" || p.pins.len() != 1)
            {
                say("not a power port");
            }
        }
        bad
    });
    println!("{} symbols, {} problems", count.into_inner(), bad.len());
    bad.iter().for_each(|b| println!("{b}"));
    assert!(bad.is_empty());
}
#[test]
fn every_installed_footprint_is_read() {
    let files = installed("footprints", "kicad_mod");
    let bad = each(&files, |file, s| {
        let f = match parse_footprint(s) {
            Ok(f) => f,
            Err(e) => return vec![format!("{file}: {e}")],
        };
        let mut bad = Vec::new();
        let mut say = |why: String| bad.push(format!("{file}: {why}"));
        let numbers: BTreeSet<_> = f.pads.iter().map(|p| &p.number).collect();
        let named = numbers.iter().filter(|n| !n.is_empty()).count();
        if named != pad_count(s) as usize {
            say(format!("{named} pads, counted {}", pad_count(s)));
        }
        if f.models.is_empty() && s.contains("(model ") && !s.contains("step\"\n\t\t(hide yes)") {
            say("no 3D body".into());
        }
        for p in &f.pads {
            let hole = p.drill.as_ref().map(|d| d.size);
            if [Some(p.size), hole]
                .iter()
                .flatten()
                .any(|s| s.x.0 <= 0 || s.y.0 <= 0)
            {
                say(format!("pad {} has no size", p.number));
            }
            if p.layers.is_empty() {
                say(format!("pad {} has no layer", p.number));
            }
            if let PadShape::Polygon(r) = &p.shape
                && (r.len() < 3 || p.drill.is_none() && !cc_geom::in_ring(Pt::default(), r))
            {
                say(format!("pad {} is not at its position", p.number));
            }
        }
        bad
    });
    println!("{} footprints, {} problems", files.len(), bad.len());
    bad.iter().for_each(|b| println!("{b}"));
    assert!(bad.is_empty());
}
#[test]
fn special_pads_and_bodies() {
    let f = parse_footprint(
        r#"(footprint "X"
 (pad "1" thru_hole rect (at 5 0 90) (size 2 1) (drill 0.8 (offset 0.5 0)) (layers "*.Cu" "*.Mask"))
 (pad "2" smd rect (at 5 5 90) (size 2 1) (drill (offset 0.5 0)) (layers "F.Cu"))
 (pad "3" smd roundrect (at 0 0) (size 4 2) (layers "F.Cu") (roundrect_rratio 0) (chamfer_ratio 0.25) (chamfer top_left))
 (pad "4" smd custom (at 0 9) (size 1 1) (layers "F.Cu") (options (clearance outline) (anchor rect))
  (primitives (gr_line (start 3 0) (end 5 0) (width 0.5)) (gr_poly (pts (xy 0 0) (xy 1 0) (xy 1 0.5)) (width 0) (fill yes))))
 (pad "5" np_thru_hole oval (at 0 20) (size 3 1) (drill oval 3 1) (layers "*.Cu"))
 (fp_circle (center 0 0) (end 1 0) (stroke (width 0.2) (type solid)) (fill solid) (layer "F.SilkS"))
 (fp_text user "${REFERENCE}" (at 0 0) (layer "F.Fab") (effects (font (size 1 1))))
 (fp_text user "+" (at 1 2 90) (layer "F.SilkS") (effects (font (size 1 1))))
 (model "${KICAD10_3DMODEL_DIR}/a.step" (offset (xyz 1 2 3)) (scale (xyz 1 1 2)) (rotate (xyz 0 0 -90)))
 (model "hidden.step" (hide yes)))"#,
    )
    .unwrap();
    let ring = |i: usize| match &f.pads[i].shape {
        PadShape::Polygon(r) => r.clone(),
        s => panic!("{s:?}"),
    };
    // The hole stays at the pad's position, the copper moves along its long side.
    assert_eq!(f.pads[0].at, Pt::mm(5., 0.));
    assert!(ring(0).contains(&Pt::mm(1.5, 0.5)) && ring(0).contains(&Pt::mm(-0.5, -0.5)));
    // Without a hole the pad itself moves: 90 degrees turns +x to up.
    assert_eq!(
        (f.pads[1].at, &f.pads[1].shape),
        (Pt::mm(5., 4.5), &PadShape::Rect)
    );
    let cut = [Pt::mm(-2., -0.5), Pt::mm(-1.5, -1.)];
    assert!(cut.iter().all(|p| ring(2).contains(p)) && ring(2).len() == 5);
    // Two pieces: one around the anchor, one at the line, each on its own copper.
    let four: Vec<_> = f.pads.iter().filter(|p| p.number == "4").collect();
    assert_eq!(four.len(), 2);
    assert!(four.iter().any(|p| p.at == Pt::mm(0., 9.)));
    assert!(
        four.iter()
            .any(|p| p.at.x.0 > 2_750_000 && (p.at.y.0 - 9_000_000).abs() < 250_000)
    );
    let slot = f.pads.last().unwrap().drill.as_ref().unwrap();
    assert_eq!((slot.size, slot.plated), (Pt::mm(3., 1.), false));
    let r = Nm(1_100_000);
    let disc = DrawingKind::Circle {
        c: Pt::default(),
        r,
    };
    assert_eq!((&f.drawings[0].kind, f.drawings[0].width), (&disc, Nm(0)));
    assert_eq!(f.drawings.len(), 2, "the placeholder is left out");
    assert_eq!(f.models.len(), 1);

    let mut b = Board::default();
    let placed = Placed {
        symbol: None,
        designator: "X1".into(),
        footprint: f,
        at: Pt::default(),
        rot: Angle(0),
        back: false,
        locked: false,
        nets: BTreeMap::new(),
    };
    b.footprints.insert(FootprintId(1), placed);
    let s = write_pcb(&Project {
        board: Some(b),
        ..Project::default()
    });
    let s = s.unwrap();
    let want = "(model \"${KICAD10_3DMODEL_DIR}/a.step\" (offset (xyz 1 2 3)) (scale (xyz 1 1 2)) (rotate (xyz 0 0 -90)))";
    assert!(s.contains(want) && s.contains("(drill oval 3 1)"), "{s}");
}
#[test]
fn units_pins_and_generic_parts() {
    let pin = |kind: &str, shape: &str, y: f64, n: &str, more: &str| {
        format!(
            r#"(pin {kind} {shape} (at 0 {y} 0) (length 2.54) {more} (name "P{n}") (number "{n}"))"#
        )
    };
    let a = pin("input", "inverted", 0., "1", "");
    let b = pin("power_in", "line", 5.08, "[2,4-5]", "(hide yes)");
    let c = pin("tri_state", "line", 0., "3", "");
    let two = |x: &str, y: &str| {
        let (p, q) = (
            pin("passive", "line", 0., x, ""),
            pin("passive", "line", 2.54, y, ""),
        );
        format!("(symbol \"Q_1_1\" {p} {q})")
    };
    let text = format!(
        r##"(kicad_symbol_lib
 (symbol "M" (symbol "M_0_1" (rectangle (start 2.54 -2.54) (end 7.62 7.62)) {b}) (symbol "M_1_1" {a}) (symbol "M_2_1" {c} {a})
  (symbol "M_1_2" {c}))
 (symbol "R" (property "Reference" "R") (property "Value" "R") {})
 (symbol "D" (property "Reference" "D") (property "Value" "D") (property "Sim.Device" "D") (property "Sim.Pins" "1=K 2=A") {})
 (symbol "1N4007" (extends "D") (property "Value" "1N4007"))
 (symbol "GND" (power) (property "Reference" "#PWR") (property "Value" "GND") (symbol "GND_1_1" {p}))
 (symbol "+5V" (power global) (property "Reference" "#PWR") (property "Value" "+5V") (symbol "+5V_1_1" {p})))"##,
        two("2", "1"),
        two("1", "2"),
        p = pin("power_in", "line", 0., "1", ""),
    );
    let parts = parse_symbols(&text).unwrap();
    let m = &parts[0];
    // The shared pins once, the repeated pin 1 once, the stacked ones on one point.
    let numbers: Vec<_> = m.pins.iter().map(|p| p.number.as_str()).collect();
    assert_eq!(numbers, ["2", "4", "5", "1", "3"]);
    assert_eq!(m.pins[0].at, m.pins[2].at);
    assert_eq!(m.pins[4].kind, PinKind::Bidirectional);
    let shift = m.pins[4].at - m.pins[3].at;
    assert!(shift != Pt::default() && shift.x.0 % 2_540_000 == 0 && shift.y.0 % 2_540_000 == 0);
    let count = |f: fn(&DrawingKind) -> bool| m.drawings.iter().filter(|d| f(&d.kind)).count();
    // The body in both units (4 lines each), one line per visible pin, one bubble, two unit names.
    assert_eq!(count(|k| matches!(k, DrawingKind::Seg(_))), 10);
    assert_eq!(count(|k| matches!(k, DrawingKind::Circle { .. })), 1);
    assert_eq!(count(|k| matches!(k, DrawingKind::Text { .. })), 2);
    let spice = |i: usize| {
        parts[i]
            .spice
            .as_ref()
            .map(|m| (m.element, m.nodes.join(" ")))
    };
    assert_eq!(spice(1), Some(('R', "1 2".into())));
    assert!(!parts[1].fields.contains_key("value"), "R is no resistance");
    assert_eq!(spice(2), Some(('D', "2 1".into())));
    assert_eq!(
        (spice(3), parts[3].fields["value"].as_str()),
        (None, "1N4007")
    );
    assert_eq!(spice(4), Some(('#', "0".into())));
    assert_eq!(
        (spice(5), parts[5].name.as_str(), parts[5].prefix.as_str()),
        (None, "+5V", "#PWR")
    );
    assert_eq!(symbol_headers(&text).unwrap().0[0].pins, 5);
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
    assert!(s.contains("(connect_pads (clearance"));
    for z in p.board.as_mut().unwrap().zones.values_mut() {
        z.filled_at = None;
        z.priority = TEARDROP;
    }
    let s2 = write_pcb(&p).unwrap();
    assert!(!s2.contains("filled_polygon") && s2.contains("(connect_pads yes (clearance"));
    if let Ok(path) = std::env::var("CC_KICAD_OUT") {
        std::fs::write(path, s).unwrap();
    }
}
