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
            if p.shown(0).drawings.is_empty() && !p.pins.is_empty() {
                say("nothing to draw");
            }
            if p.pins.iter().any(|p| p.at.x.0 % 10_000 != 0) {
                say("pin off the grid");
            }
            let units = match h.name.as_str() {
                "LM358" => Some("2 units + power"),
                "74HC00" => Some("4 units + power"),
                _ => None,
            };
            if units.is_some() && p.units_text().as_deref() != units {
                say("units");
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
        not_fitted: false,
        value: String::new(),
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
    let m = &parts[0].shown(0);
    assert_eq!(parts[0].units.len(), 2);
    let own = |u| {
        parts[0]
            .shown(u)
            .pins
            .iter()
            .map(|p| p.number.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        (own(1), own(2)),
        (
            ["2", "4", "5", "1"].map(String::from).to_vec(),
            ["2", "4", "5", "3"].map(String::from).to_vec()
        )
    );
    assert!(m.pins[0].hidden && !m.pins[3].hidden);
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
                not_fitted: false,
                value: String::new(),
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
            finish: Default::default(),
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
        Pt::mm(2., 0.)
    );
    // Half a turn more than in the model, as KiCad turns parts over the other way.
    assert_eq!(back.need("at").unwrap().arg(3), "270");
    let filled = root.need("zone").unwrap().need("filled_polygon").unwrap();
    assert_eq!(filled.need("layer").unwrap().arg(1), "B.Cu");
    assert_eq!(points(filled).unwrap().len(), 3);
    assert!(s.contains("(connect_pads (clearance 0)"));
    for z in p.board.as_mut().unwrap().zones.values_mut() {
        z.filled_at = None;
        z.fill.clear();
        z.priority = TEARDROP;
    }
    let s2 = write_pcb(&p).unwrap();
    assert!(!s2.contains("filled_polygon") && s2.contains("(connect_pads yes (clearance"));
    assert!(s2.contains("(attr (teardrop (type padvia)))") && !s.contains("teardrop"));
    // Reading it back gives the same board.
    let mut again = open_board(&s2).unwrap().project.board.unwrap();
    let same = |a: &Placed, b: &Placed| {
        assert_eq!(
            (&a.footprint, a.at, a.rot, a.back),
            (&b.footprint, b.at, b.rot, b.back)
        );
        assert_eq!((&a.nets, &a.designator), (&b.nets, &b.designator));
    };
    let old = p.board.take().unwrap();
    assert_eq!(again.footprints.len(), 2);
    old.footprints
        .values()
        .zip(again.footprints.values_mut())
        .for_each(|(a, b)| {
            b.footprint
                .pads
                .iter_mut()
                .zip(&a.footprint.pads)
                .for_each(|(b, a)| {
                    // The writer sorts the layers and repeats the copper of a drilled pad.
                    assert!(a.layers.iter().all(|l| b.layers.contains(l)));
                    b.layers.clone_from(&a.layers);
                });
            same(a, b);
        });
    assert!(old.tracks.values().eq(again.tracks.values()));
    assert!(old.vias.values().eq(again.vias.values()));
    let list = |b: &Board| b.zones.values().cloned().collect::<Vec<_>>();
    assert_eq!(list(&old), list(&again));
    assert_eq!(old.outline, again.outline);
    if let Ok(path) = std::env::var("CC_KICAD_OUT") {
        std::fs::write(path, s).unwrap();
    }
}

/// Imports files that exist only here; "p.kicad_pro" is opened when it is among them.
fn open_files(files: &[(&str, &str)]) -> Result<Import, String> {
    let find = |p: &std::path::Path| {
        let name = p.to_str().unwrap_or("");
        Ok(files.iter().find(|f| f.0 == name).map(|f| f.1.to_string()))
    };
    let host = Host {
        read: &find,
        footprint: &|_| None,
        nets: &|_| vec![],
    };
    import(std::path::Path::new(files[0].0), &host)
}
fn open_board(s: &str) -> Result<Import, String> {
    open_files(&[("p.kicad_pcb", s)])
}
#[test]
fn boards_of_several_versions() {
    let old = r#"(kicad_pcb (version 20211014) (generator pcbnew) (general (thickness 1.6))
 (layers (0 "F.Cu" signal) (1 "In1.Cu" power "GND plane") (31 "B.Cu" signal) (44 "Edge.Cuts" user) (50 "User.1" user))
 (net 0 "") (net 1 "/A{slash}B") (net 2 "GND")
 (footprint "L:F" (layer "B.Cu") (at 10 10 90) (path "/11/22") (attr smd dnp)
  (fp_text reference "U7" (at 0 0 90) (layer "B.SilkS")) (fp_line (start 0 1) (end 2 1) (layer "B.SilkS") (width 0.1))
  (pad "1" smd rect (at 1 2 100) (size 1 2) (layers "B.Cu" "B.Mask") (net 1 "/A{slash}B") (zone_connect 2))
  (pad "1" smd rect (at 5 2 90) (size 1 2) (layers "B.Cu") (net 2 "GND")))
 (gr_poly (pts (xy 0 0) (xy 50 0) (arc (start 50 0) (mid 60 10) (end 50 20)) (xy 0 20)) (layer "Edge.Cuts") (width 0.1) (fill solid))
 (segment (start 1 1) (end 2 1) (width 0.2) (layer "In1.Cu") (net 1) (tstamp 1)) (via blind (at 3 3) (size 0.6) (drill 0.3) (layers "F.Cu" "In1.Cu") (net 2) locked)
 (segment (start 1 1) (end 2 1) (width 0.2) (layer "Nope") (net 1))
 (zone (net 0) (net_name "") (layers "*.Cu") (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour not_allowed) (footprints allowed))
  (polygon (pts (xy 1 1) (xy 9 1) (xy 9 9) (xy 1 9))) (polygon (pts (xy 3 3) (xy 4 3) (xy 4 4) (xy 3 4))))
 (dimension (type aligned) (layer "User.1") (pts (xy 0 0) (xy 10 0)) (height 3) (style (thickness 0.1) (arrow_length 1) (extension_height 0.5) (extension_offset 0)) (gr_text "10 mm" (at 5 2) (layer "User.1") (effects (font (size 1 1)))))
 (strange 1))"#;
    let out = open_board(old).unwrap();
    let again = write_pcb(&out.project).unwrap();
    assert!(again.contains("exclude_from_pos_files dnp"));
    let b = out.project.board.as_ref().unwrap();
    let f = b.footprints.values().next().unwrap();
    assert_eq!(
        (f.designator.as_str(), f.back, f.rot),
        ("U7", true, Angle(270_000))
    );
    // On the board: (10, 10) + (1, 2) turned by 90 degrees.
    let pad = &f.footprint.pads[0];
    assert_eq!(
        cc_geom::place(pad.at, f.at, f.rot, f.back),
        Pt::mm(12.0, 9.0)
    );
    assert_eq!(
        (pad.rot, &pad.layers),
        (Angle(350_000), &vec![F_CU, F_MASK])
    );
    assert_eq!(f.nets["1"].0, "/A/B");
    assert_eq!(
        (
            f.nets["1_2"].0.as_str(),
            f.footprint.pads[1].number.as_str()
        ),
        ("GND", "1_2")
    );
    let t = b.tracks.values().next().unwrap();
    assert_eq!(
        (b.tracks.len(), t.layer, t.net.as_ref().unwrap().0.as_str()),
        (1, LayerId(1), "/A/B")
    );
    let v = b.vias.values().next().unwrap();
    assert!(v.locked && v.to == LayerId(1) && v.net.as_ref().unwrap().0 == "GND");
    let z = b.zones.values().next().unwrap();
    assert!(z.keepout && z.layers == [F_CU, LayerId(1), B_CU] && z.outline.len() > 8);
    assert!(
        b.outline.len() > 30
            && b.outline
                .iter()
                .all(|d| matches!(d.kind, DrawingKind::Seg(_)))
    );
    let copper: Vec<_> = b
        .layers
        .iter()
        .filter(|l| l.kind == LayerKind::Copper)
        .map(|l| l.name.as_str())
        .collect();
    assert_eq!(copper, ["F.Cu", "GND plane", "B.Cu"]);
    let bar = DrawingKind::Seg(Seg::Line {
        a: Pt::mm(0.0, 3.0),
        b: Pt::mm(10.0, 3.0),
    });
    assert!(
        b.drawings
            .values()
            .any(|d| d.kind == bar && d.layer == LayerId(50))
    );
    let all = out.warnings.join("\n");
    // Kept without a symbol.
    assert!(f.not_fitted && cc_fab::pick_place_csv(&out.project).lines().count() == 1);
    assert!(!all.contains("dnp"), "{all}");
    for word in [
        "zone_connect",
        "Nope",
        "vias, pads",
        "strange",
        "different nets",
    ] {
        assert!(all.contains(word), "{word} is missing in {all}");
    }
    // KiCad 10 has no net numbers.
    let new = r#"(kicad_pcb (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) (segment (start 0 0) (end 1 0) (width 0.2) (layer "B.Cu") (net "3")))"#;
    let b = open_board(new).unwrap().project.board.unwrap();
    let t = b.tracks.values().next().unwrap();
    assert_eq!((t.layer, t.net.clone()), (B_CU, Some(NetName("3".into()))));
}
#[test]
fn kicad_6_schematic_and_rules() {
    // Designators stand in the root file, the old way.
    let sheet = r#"(kicad_sch (version 20211123) (generator eeschema) (uuid aa) (paper "USLetter") (title_block (title "T ${V}") (rev "2"))
 (lib_symbols (symbol "Device:R" (property "Reference" "R" (id 0) (at 0 0 0)) (property "Value" "R" (id 1) (at 0 0 0))
  (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1")) (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))
 (symbol (lib_id "Device:R") (at 50.8 50.8 90) (unit 1) (in_bom no) (on_board yes) (dnp yes) (uuid bb) (property "Reference" "R?" (id 0) (at 0 0 0)) (property "Value" "1k" (id 1) (at 0 0 0)) (property "Mpn" "X" (id 4) (at 0 0 0)))
 (wire (pts (xy 46.99 50.8) (xy 40.64 50.8)) (uuid cc)) (label "IN" (at 40.64 50.8 0)) (image (at 1 1) (data "AAAA"))
 (sheet_instances (path "/" (page "1"))) (symbol_instances (path "/bb" (reference "R9") (unit 1) (value "2k") (footprint ""))))"#;
    let rules = r#"{"text_variables":{"V":"3"},"net_settings":{"classes":[{"name":"Default","clearance":0.15,"track_width":0.2,"via_diameter":0.6,"via_drill":0.3},{"name":"HV","clearance":1.0}],"netclass_patterns":[{"netclass":"HV","pattern":"/I*"}]},
 "board":{"design_settings":{"rules":{"min_clearance":0.2,"min_track_width":0.1,"min_copper_edge_clearance":0.5}}}}"#;
    let out = open_files(&[
        ("p.kicad_pro", rules),
        ("p.kicad_sch", sheet),
        ("p.kicad_pcb", "(kicad_pcb)"),
    ])
    .unwrap();
    let p = &out.project;
    let s = &p.sheets[&p.root];
    let r = s.symbols.values().next().unwrap();
    assert_eq!(
        (
            r.designator.as_str(),
            r.fields["value"].as_str(),
            r.fields["dnp"].as_str()
        ),
        ("R9", "2k", "yes")
    );
    assert_eq!(
        (r.rot, r.fields["Mpn"].as_str(), s.paper.as_str()),
        (Angle(90_000), "X", "letter")
    );
    let w = s.wires.values().next().unwrap();
    assert_eq!(
        (
            w.net_name.as_deref(),
            w.from.as_ref().map(|p| p.pin.as_str())
        ),
        (Some("IN"), Some("1"))
    );
    assert_eq!(
        (p.info["title"].as_str(), p.info["revision"].as_str()),
        ("T 3", "2")
    );
    let limits = &p.rules.values().next().unwrap().limits;
    assert_eq!(
        (limits.clearance, limits.via),
        (Some(Nm(200_000)), Some((Nm(600_000), Nm(300_000))))
    );
    assert_eq!(limits.width.unwrap().0, Nm(100_000));
    assert_eq!(p.classes.values().next().unwrap().name, "HV");
    let all = out.warnings.join("\n");
    for word in ["in_bom", "(image)", "min_copper_edge_clearance"] {
        assert!(all.contains(word), "{word} is missing in {all}");
    }
}
#[test]
fn hostile_projects_end() {
    // Two sheets that hold each other twice, a sheet that is not there and one that is not a schematic.
    let sheet = |id: &str, file: &str| {
        format!(
            "(sheet (at 0 0) (size 9 9) (uuid {id}) (property \"Sheetname\" \"{id}\") (property \"Sheetfile\" \"{file}\"))"
        )
    };
    let page = |list: &[&str]| {
        let all = list
            .iter()
            .enumerate()
            .map(|(i, f)| sheet(&format!("s{i}"), f));
        format!("(kicad_sch (uuid x) {})", all.collect::<String>())
    };
    let root = page(&["a", "a", "gone", "bad"]);
    let (a, b) = (page(&["b", "b", "p.kicad_sch"]), page(&["a", "c", "c"]));
    let c = page(&["d", "d", "d", "d", "d", "d", "d", "d"]);
    let d = page(&["e"; 60]);
    let files = [
        ("p.kicad_sch", root.as_str()),
        ("a", &a),
        ("b", &b),
        ("c", &c),
        ("d", &d),
        ("e", "(kicad_sch)"),
        ("bad", "((("),
    ];
    let out = open_files(&files).unwrap();
    assert_eq!(out.project.sheets.len(), 2000);
    assert!(io::check_tree(&out.project).is_ok());
    let all = out.warnings.join("\n");
    for word in [
        "contains itself",
        "too many sheets",
        "gone",
        "cannot be read",
    ] {
        assert!(all.contains(word), "{word} is missing in {all}");
    }
    for s in [
        "",
        "(kicad_pcb",
        "(kicad_sch)",
        "(kicad_pcb (segment (start 1e300 0) (end 0 0) (layer \"F.Cu\")))",
    ] {
        let n = open_board(s).map(|i| i.project.board.unwrap().tracks.len());
        assert!(n.is_err() || n == Ok(0));
    }
}

#[test]
fn margins_of_pads_are_read_and_written() {
    let pads = r#"(pad "1" smd rect (at 0 0) (size 1 2) (layers "F.Cu" "F.Mask" "F.Paste") (solder_mask_margin 0.05) (solder_paste_margin -0.02))
 (pad "2" smd rect (at 3 0) (size 1 2) (layers "F.Cu" "F.Mask" "F.Paste"))
 (pad "" smd rect (at 6 0) (size 1 1) (layers "F.Paste"))"#;
    let own = "(solder_mask_margin 0.1) (solder_paste_margin_ratio -0.1)";
    let f = parse_footprint(&format!("(footprint \"X\" (layer \"F.Cu\") {own} {pads})")).unwrap();
    let margin = |mask, paste, paste_ratio| PadMargin {
        mask: Nm::mm(mask),
        paste: Nm::mm(paste),
        paste_ratio,
    };
    let want = [
        margin(0.05, -0.02, -0.1),
        margin(0.1, 0.0, -0.1),
        PadMargin::default(),
    ];
    assert_eq!(f.pads.iter().map(|p| p.margin).collect::<Vec<_>>(), want);
    let board = format!(
        "(kicad_pcb (version 20240108) (generator \"x\") (setup (pad_to_mask_clearance 0.07) (pad_to_paste_clearance_ratio -0.2))
 (footprint \"X\" (layer \"F.Cu\") (at 10 10) {pads}))"
    );
    let read = open_board(&board).unwrap();
    assert!(
        !read
            .warnings
            .iter()
            .any(|w| w.contains("solder") || w.contains("pad_to")),
        "{:?}",
        read.warnings
    );
    let of = |p: &Project| -> Vec<PadMargin> {
        let b = p.board.as_ref().unwrap();
        b.footprints
            .values()
            .flat_map(|f| &f.footprint.pads)
            .map(|p| p.margin)
            .collect()
    };
    let want = [
        margin(0.05, -0.02, -0.2),
        margin(0.07, 0.0, -0.2),
        PadMargin::default(),
    ];
    assert_eq!(of(&read.project), want);
    let again = open_board(&write_pcb(&read.project).unwrap()).unwrap();
    assert_eq!(of(&again.project), want);
    // KiCad has no margin without copper: such an opening is written as large as it is.
    let mut p = read.project;
    let b = p.board.as_mut().unwrap();
    let f = b.footprints.values_mut().next().unwrap();
    f.footprint.pads[2].layers = vec![F_PASTE, F_MASK];
    f.footprint.pads[2].margin = margin(0.1, -0.05, -0.1);
    let text = write_pcb(&p).unwrap();
    let again = open_board(&text).unwrap().project.board.unwrap();
    let f = again.footprints.values().next().unwrap();
    let got: Vec<_> = f.footprint.pads[2..]
        .iter()
        .map(|p| (p.layers.clone(), p.size, p.margin))
        .collect();
    let none = PadMargin::default();
    let want = [
        (vec![F_PASTE], Pt::mm(0.7, 0.7), none),
        (vec![F_MASK], Pt::mm(1.2, 1.2), none),
    ];
    assert_eq!(got, want, "{text}");
}

#[test]
fn the_stackup_survives_kicad() {
    let mut p = samples::divider();
    let b = p.board.as_mut().unwrap();
    for l in &mut b.layers {
        if l.kind == LayerKind::Dielectric {
            (l.thickness, l.epsilon_r) = (Nm::mm(0.71), Some(4.1));
        }
    }
    let want: Vec<_> = b
        .layers
        .iter()
        .filter(|l| l.thickness.0 > 0 && l.kind != LayerKind::Silk)
        .map(|l| (l.name.clone(), l.thickness, l.epsilon_r))
        .collect();
    let text = write_pcb(&p).unwrap();
    assert!(text.contains("(general (thickness 0.8))"));
    let read = open_board(&text).unwrap().project.board.unwrap();
    let got: Vec<_> = read
        .layers
        .iter()
        .filter(|l| l.thickness.0 > 0 && l.kind != LayerKind::Silk)
        .map(|l| (l.name.clone(), l.thickness, l.epsilon_r))
        .collect();
    assert_eq!(got, want);
}
#[test]
fn margins_of_free_shapes_survive() {
    let pads = r#"(pad "1" smd custom (at 0 0) (size 0.6 0.3) (layers "F.Cu" "F.Mask" "F.Paste") (options (clearance outline) (anchor rect)) (solder_mask_margin -0.1) (solder_paste_margin 0.01) (solder_paste_margin_ratio -0.1)
  (primitives (gr_poly (pts (xy -0.5 -0.5) (xy 0.7 -0.5) (xy 0.7 0.5) (xy -0.5 0.5)) (width 0) (fill yes))))
 (pad "2" smd custom (at 5 0 90) (size 0.1 0.1) (layers "F.Cu" "F.Mask" "F.Paste") (options (clearance outline) (anchor rect)) (solder_mask_margin -0.05)
  (primitives (gr_poly (pts (xy -0.9 -0.4) (xy -0.2 -0.4) (xy -0.2 -0.05) (xy 0.2 -0.05) (xy 0.2 -0.4) (xy 0.9 -0.4) (xy 0.9 0.4) (xy 0.2 0.4) (xy 0.2 0.05) (xy -0.2 0.05) (xy -0.2 0.4) (xy -0.9 0.4)) (width 0) (fill yes))))"#;
    let board = format!(
        "(kicad_pcb (net 0 \"\") (net 1 \"A\") (footprint \"X\" (layer \"F.Cu\") (at 10 10) {pads}))"
    );
    let mut p = open_board(&board).unwrap().project;
    fn all(p: &mut Project) -> &mut Vec<Pad> {
        let b = p.board.as_mut().unwrap();
        &mut b.footprints.values_mut().next().unwrap().footprint.pads
    }
    // The share is that of the anchor: 0.01 - 0.1 * 0.6.
    let m = all(&mut p)[0].margin;
    assert_eq!(
        (m.mask, m.paste, m.paste_ratio),
        (Nm::mm(-0.1), Nm::mm(-0.05), 0.0)
    );
    let mut again = open_board(&write_pcb(&p).unwrap()).unwrap().project;
    assert_eq!(all(&mut again)[0].margin, m);

    // KiCad would stop at the narrow anchor: the two openings are pads of their own.
    all(&mut p)[1].margin.mask = Nm::mm(-0.1);
    let text = write_pcb(&p).unwrap();
    let mut again = open_board(&text).unwrap().project;
    let pads = all(&mut again);
    assert_eq!(pads.len(), 4, "{text}");
    assert_eq!(
        (&pads[1].number, &pads[1].layers),
        (&"2".into(), &vec![F_CU, F_PASTE])
    );
    for q in &pads[2..] {
        assert_eq!((q.number.as_str(), &q.layers), ("", &vec![F_MASK]));
        let ring = common::outline(q);
        let wide = |f: fn(&Pt) -> Nm| {
            ring.iter().map(f).max().unwrap() - ring.iter().map(f).min().unwrap()
        };
        assert_eq!(wide(|p| p.y), Nm::mm(0.6));
        assert!((500_000..520_000).contains(&wide(|p| p.x).0));
    }
}
#[test]
fn not_fitted_parts_are_marked_on_the_board() {
    let sheet = |dnp: &str| {
        format!(
            r#"(kicad_sch (version 20240101) (uuid aa) (lib_symbols (symbol "Device:R" (property "Reference" "R" (at 0 0 0))
  (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1")))))
 (symbol (lib_id "Device:R") (at 50.8 50.8 0) (unit 1) {dnp} (uuid bb) (property "Reference" "R9" (at 0 0 0))
  (instances (project "p" (path "/aa" (reference "R9") (unit 1))))))"#
        )
    };
    let pads = |kind: &str| {
        format!(r#"(pad "" {kind} circle (at 0 0) (size 3 3) (drill 3) (layers "*.Cu" "*.Mask"))"#)
    };
    let board = |attr: &str| {
        format!(
            r#"(kicad_pcb (footprint "R" (layer "F.Cu") (at 10 10) (path "/bb") {attr} (property "Reference" "R9" (at 0 0)) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")))
 (footprint "H" (layer "F.Cu") (at 30 10) (property "Reference" "H1" (at 0 0)) {}))"#,
            pads("np_thru_hole")
        )
    };
    let open = |dnp: &str, attr: &str| {
        let (s, b) = (sheet(dnp), board(attr));
        open_files(&[
            ("p.kicad_pro", "{}"),
            ("p.kicad_sch", &s),
            ("p.kicad_pcb", &b),
        ])
        .unwrap()
    };
    let text = write_pcb(&open("(dnp yes)", "").project).unwrap();
    assert!(
        text.contains("(attr smd exclude_from_pos_files dnp)"),
        "{text}"
    );
    assert!(
        text.contains("(attr through_hole exclude_from_pos_files exclude_from_bom)"),
        "{text}"
    );
    let fitted = open("", "(attr smd)");
    assert!(cc_fab::not_fitted(&fitted.project).is_empty());
    assert!(!write_pcb(&fitted.project).unwrap().contains("dnp"));
    // The board alone says so.
    let read = open("", "(attr smd exclude_from_pos_files dnp)");
    assert_eq!(cc_fab::not_fitted(&read.project).len(), 1);
    let said = read.warnings.join("\n");
    assert!(
        said.contains("not fitted on the board") && !said.contains("attribute"),
        "{said}"
    );
}

#[test]
fn rules_for_places_and_nets_come_back() {
    let net = |n: &str| NetName(n.into());
    let gap = |c: i64| Limits {
        clearance: Some(Nm(c)),
        ..Default::default()
    };
    let square =
        |x: f64| [(x, 0.0), (x + 9.0, 0.0), (x + 9.0, 9.0), (x, 9.0)].map(|(x, y)| Pt::mm(x, y));
    let mut p = open_board(
        r#"(kicad_pcb (layers (0 "F.Cu" signal) (31 "B.Cu" signal)) (net 1 "/A") (net 2 "B") (net 3 "it's")
 (segment (start 0 0) (end 1 0) (width 0.2) (layer "F.Cu") (net 1)) (segment (start 0 5) (end 1 5) (width 0.2) (layer "F.Cu") (net 2))
 (segment (start 0 9) (end 1 9) (width 0.2) (layer "F.Cu") (net 3)))"#,
    )
    .unwrap()
    .project;
    let fine = Limits {
        width: Some((Nm::mm(0.1), Nm::mm(0.15), Nm::mm(3.0))),
        via: Some((Nm::mm(0.5), Nm::mm(0.25))),
        annular: Some(Nm::mm(0.11)),
        ..gap(100_000)
    };
    let pair = Limits {
        pair_gap: Some(Nm::mm(0.15)),
        ..gap(150_000)
    };
    let mut all = vec![
        ("BGA \"x\"", Scope::Area(square(0.0).to_vec()), fine),
        (
            "High voltage",
            Scope::Area(square(20.0).to_vec()),
            gap(500_000),
        ),
        ("Clock", Scope::Net(net("it's")), gap(300_000)),
        ("USB", Scope::Pair(net("/A"), net("B")), pair),
    ];
    for (name, scope, limits) in all.clone() {
        let name = name.into();
        let rule = Rule {
            name,
            scope,
            limits,
        };
        p.rules.insert(RuleId::new(), rule);
    }
    let class = NetClass {
        soft_width: false,
        soft_via: false,

        name: "Fine".into(),
        nets: vec![net("B")],
        limits: gap(180_000),
        vias: Default::default(),
    };
    p.classes.insert(ClassId(1), class);
    let base = Limits {
        width: Some((Nm::mm(0.15), Nm::mm(0.25), Nm::mm(5.0))),
        ..gap(200_000)
    };
    let (board, rules) = (write_pcb(&p).unwrap(), write_rules(&p, &base));
    assert!(own_rules(&rules) && !own_rules(&rules.replace("0.5mm", "0.4mm")));
    let pro = r#"{"net_settings": {"classes": [{"name": "Default", "clearance": 0.2}, {"name": "Fine", "clearance": 0.18}],
 "netclass_patterns": [{"netclass": "Fine", "pattern": "B"}]}}"#;
    let open = |rules: &str| {
        open_files(&[
            ("p.kicad_pro", pro),
            ("p.kicad_pcb", &board),
            ("p.kicad_dru", rules),
        ])
        .unwrap()
    };
    let back = open(&rules);
    let said = back.warnings.join("\n");
    assert!(!said.contains("rule"), "{said}\n{rules}");
    assert!(back.project.board.unwrap().drawings.is_empty());
    let mut found: Vec<_> = back.project.rules.into_values().collect();
    let whole = found.iter().position(|r| r.scope == Scope::All).unwrap();
    assert_eq!(found.remove(whole).limits, base);
    all[0].0 = "BGA _x_";
    all.sort_by_key(|r| r.0);
    found.sort_by(|a, b| a.name.cmp(&b.name));
    let found: Vec<_> = found
        .iter()
        .map(|r| (r.name.as_str(), r.scope.clone(), r.limits.clone()))
        .collect();
    assert_eq!(found, all);
    // Without the rules the areas are only drawings; what has no counterpart is told.
    let other = open(
        "(version 1)\n# (rule no)\n(rule edge (constraint edge_clearance (min 1mm)))\n(rule top (layer outer) (constraint clearance (min 1mm)))\n(rule odd (condition \"A.Width > 1mm\") (constraint clearance (min 1mm)))\n(rule gone (condition \"A.NetName == 'Q*'\") (constraint clearance (min 1mm)))",
    );
    assert!(!other.project.board.unwrap().drawings.is_empty());
    assert_eq!(other.project.rules.len(), 1);
    let said = other.warnings.join("\n");
    for word in [": edge", ": top", ": odd", ": gone", "drawn as lines"] {
        assert!(said.contains(word), "{word} is missing in {said}");
    }
}

/// The width and the via of a KiCad class are what new copper gets; the areas and the board say what is allowed.
#[test]
fn a_preferred_width_is_no_limit() {
    let mut p = open_board(
        r#"(kicad_pcb (layers (0 "F.Cu" signal) (31 "B.Cu" signal)) (net 1 "B") (segment (start 0 0) (end 1 0) (width 0.3) (layer "F.Cu") (net 1)))"#,
    )
    .unwrap()
    .project;
    let ring = [(0.0, 0.0), (50.0, 0.0), (50.0, 50.0), (0.0, 50.0)];
    let area = Rule {
        name: "Fine".into(),
        scope: Scope::Area(ring.map(|(x, y)| Pt::mm(x, y)).to_vec()),
        limits: Limits {
            width: Some((Nm::mm(0.4), Nm::mm(0.5), Nm::mm(0.8))),
            ..Default::default()
        },
    };
    p.rules.insert(RuleId::new(), area);
    let base = Limits {
        width: Some((Nm::mm(0.2), Nm::mm(0.25), Nm::mm(5.0))),
        ..Default::default()
    };
    let (board, rules) = (write_pcb(&p).unwrap(), write_rules(&p, &base));
    let pro = r#"{"board": {"design_settings": {"rules": {"min_track_width": 0.2, "min_via_diameter": 0.5}}},
 "net_settings": {"classes": [{"name": "Default", "clearance": 0.2, "track_width": 0.25, "via_diameter": 0.8, "via_drill": 0.4},
 {"name": "Power", "clearance": 0.2, "track_width": 1.0, "via_diameter": 1.0, "via_drill": 0.5}],
 "netclass_patterns": [{"netclass": "Power", "pattern": "B"}]}}"#;
    let open = |rules: &str| {
        let files = [
            ("p.kicad_pro", pro),
            ("p.kicad_pcb", &board[..]),
            ("p.kicad_dru", rules),
        ];
        open_files(&files).unwrap().project
    };
    let class = |p: &Project| p.classes.values().next().unwrap().clone();
    let c = class(&open(&rules));
    assert!(c.soft_width && c.soft_via);
    assert_eq!(c.limits.width.unwrap().1, Nm::mm(1.0));
    assert_eq!((c.firm().width, c.firm().via), (None, None));
    assert!(!write_rules(&open(&rules), &base).contains("Power: track width"));
    // A custom rule for the class is a limit; the side it leaves open is that of the board.
    let only = "(version 1)\n(rule p (condition \"A.NetClass == 'Power'\") (constraint track_width (max 2mm)))";
    let c = class(&open(only));
    assert_eq!(
        c.firm().width,
        Some((Nm::mm(0.2), Nm::mm(0.2), Nm::mm(2.0)))
    );
    assert_eq!(c.firm().via, None);
}
#[test]
fn symbol_names_are_unescaped() {
    let all = "ab {x} {slash} a/b\\c\"d<e>f:g";
    assert_eq!(import::clean(&escape(all)), all);
    let text = r#"(kicad_symbol_lib (symbol "A{lt}1" (property "Reference" "U")) (symbol "B{slash}2" (extends "A{lt}1")))"#;
    let heads = symbol_headers(text).unwrap().0;
    let names: Vec<_> = heads.iter().map(|h| (&h.name[..], &h.prefix[..])).collect();
    assert_eq!(names, [("A<1", "U"), ("B/2", "U")]);
    assert_eq!(parse_symbol(text, "B/2").unwrap().name, "B/2");
}

#[test]
fn values_of_a_board_without_a_schematic_stay() {
    let mut p = samples::divider();
    let b = p.board.as_mut().unwrap();
    let f = b.footprints.values_mut().next().unwrap();
    (f.symbol, f.value) = (None, "4k7 1%".into());
    let name = f.designator.clone();
    let read = open_board(&write_pcb(&p).unwrap()).unwrap().project;
    let values = |p: &Project| -> BTreeMap<String, String> {
        let all = p.board.as_ref().unwrap().footprints.values();
        all.map(|f| (f.designator.clone(), f.value.clone()))
            .collect()
    };
    assert_eq!(values(&read)[&name], "4k7 1%");
    let list = cc_fab::bom_csv(&read);
    assert!(list.contains("4k7 1%"), "{list}");
    assert!(cc_fab::pick_place_csv(&read).contains("4k7 1%"));
}

#[test]
fn vias_keep_their_solder_mask_and_filling() {
    let read = |version: u32, setup: &str, via: &str| {
        let text = format!(
            "(kicad_pcb (version {version}) (setup {setup}) (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal))
              (via (at 1 1) (size 0.8) (drill 0.4) (layers \"F.Cu\" \"B.Cu\") {via}))"
        );
        let b = open_board(&text).unwrap().project.board.unwrap();
        let v = b.vias.values().next().unwrap();
        let done = b.via(v);
        (done.open, done.hole)
    };
    let (old, new) = (20_240_108, 20_260_206);
    let covered = [false, false];
    assert_eq!(read(old, "", ""), (covered, Hole::Empty));
    assert_eq!(
        read(new, "(tenting front back)", ""),
        (covered, Hole::Empty)
    );
    // KiCad 9 names what is covered; what a via does not name is as on the board.
    assert_eq!(
        read(old, "(tenting front)", "(tenting back)"),
        (covered, Hole::Empty)
    );
    assert_eq!(
        read(new, "(tenting none)", "(tenting none)").0,
        [true, true]
    );
    assert_eq!(
        read(new, "", "(tenting (front no) (back none))").0,
        [true, false]
    );
    assert_eq!(read(new, "(filling yes)", ""), (covered, Hole::Filled));
    assert_eq!(read(old, "(filling yes)", ""), (covered, Hole::Empty));
    assert_eq!(read(new, "(filling yes)", "(filling no)").1, Hole::Empty);
    assert_eq!(read(old, "(filling yes)", "(filling none)").1, Hole::Filled);
    assert_eq!(read(new, "", "(capping yes) (filling yes)").1, Hole::Capped);
    assert_eq!(
        read(new, "", "(plugging (front no) (back yes))").1,
        Hole::Plugged
    );

    // Every pair of a board and a via comes back.
    let mut p = samples::divider();
    let covers = [None, Some(Cover::Covered), Some(Cover::Open)];
    let holes = [
        None,
        Some(Hole::Empty),
        Some(Hole::Plugged),
        Some(Hole::Filled),
        Some(Hole::Capped),
    ];
    let mut all = Vec::new();
    for hole in holes {
        for front in covers {
            all.extend(covers.map(|back| ViaFinish { front, back, hole }));
        }
    }
    for usual in &all {
        let b = p.board.as_mut().unwrap();
        b.finish.vias = *usual;
        b.vias = (0u32..)
            .zip(&all)
            .map(|(i, f)| {
                let via = Via {
                    net: None,
                    at: Pt::mm(f64::from(i), 1.0),
                    size: Nm(800_000),
                    drill: Nm(400_000),
                    from: F_CU,
                    to: B_CU,
                    locked: false,
                    finish: *f,
                };
                (ViaId(u128::from(i)), via)
            })
            .collect();
        let again = open_board(&write_pcb(&p).unwrap()).unwrap();
        let again = again.project.board.unwrap();
        let b = p.board.as_ref().unwrap();
        let list = |b: &Board| {
            let mut v: Vec<_> = b.vias.values().map(|v| (v.at.x, b.via(v))).collect();
            v.sort_by_key(|v| v.0);
            v
        };
        assert!(list(b) == list(&again), "{usual:?}");
    }
}
