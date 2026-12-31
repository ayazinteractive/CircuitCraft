use crate::product::Loaded;
use crate::tests::capsule;
use crate::*;
use cc_model::*;
use std::f64::consts::PI;
use std::path::PathBuf;
use std::process::Command;

const KICAD: &str = "/Applications/KiCad/KiCad.app/Contents";

type Box3 = [[f64; 3]; 2];
fn boxed(t: &[Triangle]) -> Box3 {
    let corner = |start: f32, pick: fn(f32, f32) -> f32| {
        [0, 1, 2].map(|k| {
            f64::from(
                t.iter()
                    .flat_map(|t| t.at)
                    .fold(start, |v, p| pick(v, p[k])),
            )
        })
    };
    [corner(f32::MAX, f32::min), corner(f32::MIN, f32::max)]
}
/// The boxes of all placed solids.
fn boxes(l: &Loaded) -> Vec<Box3> {
    let ends = l.bodies.iter().skip(1).copied().chain([l.tris.len()]);
    let all = l.bodies.iter().zip(ends);
    all.map(|(a, b)| boxed(&l.tris[*a..b])).collect()
}
fn apart(a: &Box3, b: &Box3) -> f64 {
    let all = a.iter().flatten().zip(b.iter().flatten());
    all.map(|(a, b)| (a - b).abs()).fold(0.0, f64::max)
}
fn folder(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("cc-step-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn drawing(kind: DrawingKind) -> Drawing {
    Drawing {
        layer: EDGE,
        width: Nm(0),
        kind,
    }
}
fn pad(at: Pt, w: f64, h: f64, plated: bool) -> Pad {
    Pad {
        number: "1".into(),
        at,
        rot: Angle(0),
        size: Pt::mm(w + 1.0, h + 1.0),
        shape: PadShape::Oval,
        drill: Some(Drill {
            size: Pt::mm(w, h),
            plated,
        }),
        layers: vec![F_CU, B_CU],
        margin: PadMargin::default(),
    }
}
fn model(path: &str) -> Model3d {
    Model3d {
        path: path.into(),
        offset: [1.0, 2.0, 3.0],
        scale: [1.0; 3],
        rotate: [90.0, 0.0, 0.0],
    }
}
fn part(name: &str, at: Pt, back: bool, pads: Vec<Pad>, models: Vec<Model3d>) -> Placed {
    Placed {
        symbol: None,
        designator: name.into(),
        footprint: Footprint {
            pads,
            models,
            ..Footprint::default()
        },
        at,
        rot: Angle(30_000),
        back,
        locked: false,
        nets: Default::default(),
        not_fitted: false,
        value: String::new(),
    }
}
/// 40 x 30 mm with round corners of 5 mm and a round cutout of 3 mm radius, far from the sheet's corner.
fn board(parts: Vec<Placed>) -> Board {
    let p = |x: f64, y: f64| Pt::mm(100.0 + x, 50.0 + y);
    let k = 5.0 * (1.0 - 0.5f64.sqrt());
    let line = |a, b| drawing(DrawingKind::Seg(Seg::Line { a, b }));
    let arc = |a, mid, b| drawing(DrawingKind::Seg(Seg::Arc { a, mid, b }));
    Board {
        outline: vec![
            line(p(5.0, 0.0), p(35.0, 0.0)),
            arc(p(35.0, 0.0), p(40.0 - k, k), p(40.0, 5.0)),
            line(p(40.0, 25.0), p(40.0, 5.0)),
            arc(p(40.0, 25.0), p(40.0 - k, 30.0 - k), p(35.0, 30.0)),
            // The ends are some micrometres apart, as in many real files.
            line(p(5.0, 30.0), p(34.999, 30.0)),
            arc(p(0.0, 25.0), p(k, 30.0 - k), p(5.0, 30.0)),
            line(p(0.0, 25.0), p(0.0, 5.0)),
            line(p(0.0, 5.0), p(0.0, 25.0)),
            arc(p(0.0, 5.0), p(k, k), p(5.0, 0.0)),
            drawing(DrawingKind::Circle {
                c: p(20.0, 15.0),
                r: Nm::mm(3.0),
            }),
        ],
        footprints: (1..).map(FootprintId).zip(parts).collect(),
        ..Board::default()
    }
}
fn options<'a>(cancel: &'a Cancel) -> Options<'a> {
    Options {
        name: "It's a \u{fc}ber-board",
        parts: true,
        vias: false,
        fitted: &|f| f.designator != "DNP",
        locate: |p| Some(PathBuf::from(p)).filter(|p| p.is_file()),
        cancel,
    }
}

#[test]
fn the_board_is_one_closed_solid_with_arcs_and_holes() {
    let slot = pad(Pt::default(), 1.0, 3.0, false);
    let edge = pad(Pt::default(), 2.0, 2.0, true);
    let twice = vec![
        pad(Pt::default(), 1.0, 1.0, true),
        pad(Pt::default(), 1.0, 1.0, true),
    ];
    let mut b = board(vec![
        part("J1", Pt::mm(110.0, 60.0), true, vec![slot], vec![]),
        part("J2", Pt::mm(100.0, 65.0), false, vec![edge], vec![]),
        part("J3", Pt::mm(130.0, 60.0), false, twice, vec![]),
    ]);
    let via = |at, to| Via {
        net: None,
        at,
        size: Nm::mm(0.6),
        drill: Nm::mm(0.4),
        from: F_CU,
        to,
        locked: false,
        finish: Default::default(),
    };
    b.vias.insert(ViaId(1), via(Pt::mm(105.0, 70.0), B_CU));
    b.vias
        .insert(ViaId(2), via(Pt::mm(106.0, 70.0), LayerId(1)));
    let cancel = Cancel::default();
    let mut o = options(&cancel);
    // Corners, cutout, slot, half a hole on the edge, a round hole.
    let plain = 1200.0 - (4.0 - PI) * 25.0 - PI * 9.0;
    let area = plain - (PI / 4.0 + 2.0) - PI / 2.0 - PI / 4.0;
    for (vias, area) in [(false, area), (true, area - PI * 0.04)] {
        o.vias = vias;
        let e = export(&b, &o).unwrap();
        assert_eq!(e.notes.len(), 1 + usize::from(vias), "{:?}", e.notes);
        assert_eq!((e.origin, e.size), (Pt::mm(100.0, 80.0), [40.0, 30.0, 1.6]));
        let l = parse(&e.bytes, 0.001).unwrap();
        assert!(l.failed.is_empty(), "{:?}", l.failed);
        assert_eq!((l.seams.0, l.volumes.len()), (0, 1));
        assert!(
            (l.volumes[0] / (area * 1.6) - 1.0).abs() < 1e-4,
            "{} {}",
            l.volumes[0],
            area * 1.6
        );
        let off = apart(&boxed(&l.tris), &[[0.0; 3], [40.0, 30.0, 1.6]]);
        assert!(off < 1e-5, "{off}");
        assert_eq!(l.tris[0].color, [24, 84, 54]);
        assert_eq!(e.bytes, export(&b, &o).unwrap().bytes);
        let text = String::from_utf8(e.bytes).unwrap();
        assert!(text.contains("'It''s a \\X2\\00FC\\X0\\ber-board'"));
        // The circle on the edge starts on the board, so what is left of it are two arcs.
        assert_eq!(
            text.matches("CYLINDRICAL_SURFACE").count(),
            4 + 2 + 2 + 1 + 1 + 1 + usize::from(vias)
        );
    }
    b.outline.remove(0);
    assert!(export(&b, &o).err().unwrap().contains("not closed"));
    cancel.cancel();
    let whole = board(vec![]);
    assert_eq!(
        export(&whole, &options(&cancel)).err().unwrap(),
        "Cancelled"
    );
}
#[test]
fn parts_are_placed_once_copied_and_reported() {
    let d = folder("parts");
    let (good, bad) = (d.join("good.step"), d.join("bad.step"));
    std::fs::write(&good, capsule(true)).unwrap();
    std::fs::write(&bad, "ISO-10303-21;\nDATA;\n#1=A(;\n").unwrap();
    let (good, bad) = (good.display().to_string(), bad.display().to_string());
    let scaled = Model3d {
        scale: [1.0, 1.0, 2.0],
        ..model(&good)
    };
    let at = Pt::mm(110.0, 60.0);
    let b = board(vec![
        part("R1", at, false, vec![], vec![model(&good)]),
        part(
            "R2",
            at,
            true,
            vec![],
            vec![model(&good), model("none.step")],
        ),
        part("R3", at, false, vec![], vec![scaled]),
        part("R4", at, false, vec![], vec![model(&bad)]),
        part("R5", at, false, vec![], vec![]),
        part("DNP", at, false, vec![], vec![model(&good)]),
    ]);
    let cancel = Cancel::default();
    let mut o = options(&cancel);
    let e = export(&b, &o).unwrap();
    let missing: Vec<&str> = e.missing.iter().map(|m| &*m.designator).collect();
    assert_eq!(missing, ["R2", "R3", "R4", "R5"], "{:?}", e.missing);
    assert!(e.missing[1].reason.contains("scaled"));
    assert_eq!((e.parts, e.models), (2, 1));
    let text = String::from_utf8(e.bytes.clone()).unwrap();
    assert_eq!(text.matches("SPHERICAL_SURFACE").count(), 1);
    assert_eq!(text.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE").count(), 3);
    assert!(text.contains("'R1'") && text.contains("'R2'") && !text.contains("DNP"));

    // Where the canvas shows them: scaled, turned clockwise around x, shifted, then placed like the pads.
    let l = parse(&e.bytes, 0.01).unwrap();
    assert!(l.failed.is_empty() && l.seams.0 == 0, "{:?}", l.failed);
    let own = parse(&capsule(true), 0.01).unwrap().tris;
    for (k, back) in [false, true].into_iter().enumerate() {
        let part = &l.tris[l.bodies[k + 1]..][..own.len()];
        for (from, to) in own.iter().zip(part) {
            assert_eq!(from.color, to.color);
            for (p, q) in from.at.iter().zip(to.at) {
                let [x, y, z] = p.map(f64::from);
                let [x, y, z] = [x + 1.0, z + 2.0, 3.0 - y];
                let spot = cc_geom::place(Pt::mm(x, -y), at, Angle(30_000), back);
                let want = [
                    spot.x.to_mm() - 100.0,
                    80.0 - spot.y.to_mm(),
                    if back { -z } else { 1.6 + z },
                ];
                assert!(
                    want.iter()
                        .zip(q)
                        .all(|(a, b)| (a - f64::from(b)).abs() < 1e-4),
                    "{want:?} {q:?}"
                );
            }
        }
    }
    o.parts = false;
    let bare = export(&b, &o).unwrap();
    assert!(bare.missing.is_empty() && bare.parts == 0);
    assert_eq!(parse(&bare.bytes, 0.1).unwrap().bodies.len(), 1);
    let _ = std::fs::remove_dir_all(d);
}
#[test]
fn damaged_models_do_not_damage_the_file() {
    let d = folder("damaged");
    let path = d.join("m.step");
    let b = board(vec![part(
        "X",
        Pt::mm(110.0, 60.0),
        false,
        vec![],
        vec![model(&path.display().to_string())],
    )]);
    let cancel = Cancel::default();
    let mut seed = 7_u64;
    let mut random = |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % n
    };
    let good = capsule(true);
    let (mut kept, mut left) = (0, 0);
    for _ in 0..500 {
        let mut bad = good.clone();
        let i = random(bad.len());
        match random(3) {
            0 => bad[i] = b"0123456789().,#'E-$*;\n\xff"[random(23)],
            1 => drop(bad.remove(i)),
            _ => drop(bad.splice(i..i, *b"#1=X(#2);")),
        }
        std::fs::write(&path, &bad).unwrap();
        let e = export(&b, &options(&cancel)).unwrap();
        assert_eq!(e.parts + e.missing.len(), 1);
        let l = parse(&e.bytes, 0.1).unwrap();
        assert!(
            l.failed.iter().all(|f| f == face::CROSSED),
            "{:?}",
            l.failed
        );
        assert_eq!(l.bodies.len(), 1 + e.parts);
        assert!(e.bytes.is_ascii());
        // Every reference has its record.
        let file = part21::File::new(&e.bytes).unwrap();
        for (_, r) in file.all(|_| true) {
            let mut ids = Vec::new();
            r.0.iter()
                .flat_map(|p| &p.args)
                .for_each(|v| v.refs(&mut ids));
            assert!(ids.iter().all(|i| file.get(*i).is_ok()));
        }
        kept += e.parts;
        left += e.missing.len();
    }
    assert!(kept > 50 && left > 50, "{kept} {left}");
    let _ = std::fs::remove_dir_all(d);
}

/// Exports the project here and with KiCad, and compares every solid.
fn against_kicad(tag: &str, open: &str, from: &Path) {
    let d = folder(tag);
    let mut s = cc_engine::Session::new(Project::default());
    s.execute(open, &serde_json::json!({"path": from})).unwrap();
    // Some parts to the other side, and one turned.
    let ids: Vec<_> = s
        .project()
        .board
        .as_ref()
        .unwrap()
        .footprints
        .keys()
        .copied()
        .collect();
    for (i, id) in ids.iter().enumerate() {
        let id = serde_json::json!({ "id": id });
        if i % 2 == 1 {
            let _ = s.execute("board.flip", &id); // some are locked
        }
        if i % 4 == 1 {
            let _ = s.execute("board.rotate", &id);
        }
    }
    let (ours, pcb, theirs) = (d.join("a.step"), d.join("a.kicad_pcb"), d.join("k.step"));
    let start = std::time::Instant::now();
    let r = s
        .execute("export.step", &serde_json::json!({"path": ours}))
        .unwrap();
    let ms = start.elapsed().as_millis();
    s.execute("pour.fill", &serde_json::json!({})).unwrap();
    s.execute("export.kicad_pcb", &serde_json::json!({"path": pcb}))
        .unwrap();
    let origin: Pt = serde_json::from_value(r["origin"].clone()).unwrap();
    // KiCad does not look for the STEP file next to a VRML file that is not installed.
    let text = std::fs::read_to_string(&pcb).unwrap();
    // The KiCad file has no stackup, only a thickness that is always 1.6 mm.
    let high = format!("(thickness {})", r["size_mm"][2]);
    let text = text
        .replace(".wrl", ".step")
        .replacen("(thickness 1.6)", &high, 1);
    std::fs::write(&pcb, text).unwrap();
    let mut c = Command::new(format!("{KICAD}/MacOS/kicad-cli"));
    c.args([
        "pcb",
        "export",
        "step",
        "--force",
        "--subst-models",
        "--user-origin",
    ]);
    c.arg(format!("{}x{}mm", origin.x.to_mm(), origin.y.to_mm()));
    for v in 6..=10 {
        let models = format!("{KICAD}/SharedSupport/3dmodels");
        c.env(format!("KICAD{v}_3DMODEL_DIR"), models);
    }
    let out = c
        .arg("-o")
        .arg(&theirs)
        .arg(&pcb)
        .env("KICAD_CONFIG_HOME", d.join("cfg"))
        .output()
        .unwrap();
    assert!(out.status.success() && theirs.exists(), "{out:?}");
    let [a, k] = [&ours, &theirs].map(|p| parse(&std::fs::read(p).unwrap(), 0.02).unwrap());
    assert!(a.failed.is_empty(), "{:?}", a.failed);
    assert_eq!((a.seams.0, k.seams.0), (0, 0));
    let (x, y) = (boxes(&a), boxes(&k));
    // KiCad's board is the laminate alone, without copper and mask; the area has to be the same.
    let flat = |b: &Box3| [[b[0][0], b[0][1], 0.0], [b[1][0], b[1][1], 0.0]];
    let theirs_at = y
        .iter()
        .position(|b| apart(&flat(b), &flat(&x[0])) < 0.001)
        .unwrap();
    let (high, low) = (x[0][1][2], y[theirs_at][1][2] - y[theirs_at][0][2]);
    let area = a.volumes[0] / high;
    let off = |v: &f64| (v / low / area - 1.0).abs();
    let near = k
        .volumes
        .iter()
        .min_by(|p, q| off(p).total_cmp(&off(q)))
        .unwrap();
    // Parts of the back stand on z = 0 here and as far below it as copper and mask are thick in KiCad.
    let part = |b: &Box3, c: &Box3| {
        let z = [0, 1].map(|k| (b[k][2] - c[k][2]).abs());
        (apart(&flat(b), &flat(c)), z[0].max(z[1]))
    };
    let far: Vec<(f64, f64)> = x[1..]
        .iter()
        .map(|b| {
            let all = y.iter().map(|c| part(b, c));
            all.min_by(|p, q| (p.0 + p.1).total_cmp(&(q.0 + q.1)))
                .unwrap()
        })
        .collect();
    let worst = far.iter().map(|f| f.0).fold(0.0, f64::max);
    let up = far.iter().map(|f| f.1).fold(0.0, f64::max);
    println!(
        "{tag}: {ms} ms, {} KB; {} parts, {} models, {} solids (KiCad {}); board {:.3} mm3, {high:.2} mm high, area {area:.4} mm2 (KiCad {near:.3} mm3, {low:.2} mm, {:.4} mm2); boxes of solids at most {worst:.5} mm apart, {up:.3} mm in height; missing {}",
        ours.metadata().unwrap().len() / 1024,
        r["parts"],
        r["models"],
        x.len(),
        y.len(),
        a.volumes[0],
        near / low,
        r["missing"],
    );
    println!("{}", String::from_utf8_lossy(&out.stdout));
    assert_eq!(x.len(), y.len());
    assert!(off(near) < 1e-5 && worst < 0.001 && up < 0.1, "{far:?}");
    if std::env::var_os("STEP_KEEP").is_none() {
        let _ = std::fs::remove_dir_all(d);
    } else {
        println!("{}", d.display());
    }
}
#[test]
fn the_same_as_kicad() {
    if !Path::new(KICAD).exists() {
        println!("skipped: KiCad is not installed");
        return;
    }
    for name in [
        "Arduino_Uno/Arduino_Uno",
        "Arduino_Mega/Arduino_Mega",
        "RaspberryPi-HAT/RaspberryPi-HAT",
        "BeagleBone-Black-Cape/BeagleBone-Black-Cape",
        "STM32_Nucleo-64_Morpho/STM_Nucleo64_Morpho",
        "Arduino_Pro_Mini/Arduino_Pro_Mini",
        "Edgeberry_Cartridge/Edgeberry_cartridge_template",
        "stm32f100-discovery-shield/stm32f100-discovery-shield",
    ] {
        let from = format!("{KICAD}/SharedSupport/template/{name}.kicad_pcb");
        let tag = name.split('/').next().unwrap();
        against_kicad(tag, "project.import_kicad", Path::new(&from));
    }
}
/// `STEP_PROJECT=folder cargo test -p cc-step -- --ignored --nocapture a_project`
#[test]
#[ignore]
fn a_project_the_same_as_kicad() {
    let from = std::env::var("STEP_PROJECT").unwrap();
    against_kicad("project", "project.open", Path::new(&from));
}

/// `cargo test --release -p cc-step -- --ignored --nocapture five_hundred`
#[test]
#[ignore]
fn five_hundred_different_models() {
    let mut all = Vec::new();
    crate::tests::files(&Path::new(KICAD).join("SharedSupport/3dmodels"), &mut all);
    all.sort();
    let step = (all.len() / 500).max(1);
    let alone = |p: &PathBuf| load(p, 0.1).unwrap().seams.0;
    let open: usize = all.iter().step_by(step).take(500).map(alone).sum();
    println!("open edges in the models themselves: {open}");
    let parts = all
        .iter()
        .step_by(step)
        .take(500)
        .enumerate()
        .map(|(i, p)| {
            let m = Model3d {
                offset: [0.0; 3],
                rotate: [0.0; 3],
                ..model(&p.display().to_string())
            };
            let at = Pt::mm(
                100.0 + (i % 25) as f64 * 10.0,
                50.0 + (i / 25) as f64 * 10.0,
            );
            part(&format!("U{i}"), at, i % 2 == 1, vec![], vec![m])
        });
    let cancel = Cancel::default();
    let start = std::time::Instant::now();
    let e = export(&board(parts.collect()), &options(&cancel)).unwrap();
    println!(
        "{} parts, {} MB, {:?}, missing {:?}",
        e.parts,
        e.bytes.len() >> 20,
        start.elapsed(),
        e.missing
    );
    let start = std::time::Instant::now();
    // The reader stops at three million triangles.
    match parse(&e.bytes, 0.1) {
        Ok(l) => println!(
            "{} solids, open edges {}, {:?}, {:?}",
            l.bodies.len(),
            l.seams.0,
            l.failed,
            start.elapsed()
        ),
        Err(e) => println!("{e}"),
    }
}
/// `cargo test --release -p cc-step -- --ignored --nocapture every_model_is_copied`
#[test]
#[ignore]
fn every_model_is_copied() {
    let mut all = Vec::new();
    crate::tests::files(&Path::new(KICAD).join("SharedSupport/3dmodels"), &mut all);
    let mut left = 0;
    for p in &all {
        if let Err(why) = crate::write::Pen::new("").model(p) {
            left += 1;
            println!("{}: {why}", p.display());
        }
    }
    println!("{} of {} models copied", all.len() - left, all.len());
}
