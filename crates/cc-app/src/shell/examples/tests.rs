//! Draws the examples with the program's own commands and checks what is in it.
use super::*;
use cc_engine::Session;
use cc_model::{Analysis, AnalysisId};
use serde_json::{Value, json};

const G: i64 = 1_270_000;
fn at(x: i64, y: i64) -> Value {
    json!({"x": x * G, "y": y * G})
}
fn run(s: &mut Session, id: &str, q: Value) -> Value {
    s.execute(id, &q)
        .unwrap_or_else(|e| panic!("{id} {q}: {}", e.message))
}
/// Name, designator, value, x, y and rotation; "<" before the name mirrors it.
type Parts<'a> = &'a [(&'a str, &'a str, &'a str, i64, i64, i64)];
/// Draws the parts, and wires with the name of their net.
fn draw(name: &str, parts: Parts, wires: &[(&[(i64, i64)], &str)], a: Analysis) -> Session {
    let mut s = Session::new(cc_model::Project::default());
    run(&mut s, "project.new", json!({}));
    for (part, designator, value, x, y, deg) in parts {
        let plain = part.trim_start_matches('<');
        let mut q = json!({"part": plain, "at": at(*x, *y), "rot": deg * 1000});
        if !designator.is_empty() {
            q["designator"] = json!(designator);
            q["value"] = json!(value);
        }
        let placed = run(&mut s, "schematic.place", q);
        if plain != *part {
            run(&mut s, "schematic.mirror", json!({"id": placed["id"]}));
        }
    }
    for (path, net) in wires {
        let path: Vec<_> = path.iter().map(|(x, y)| at(*x, *y)).collect();
        let mut q = json!({"path": path});
        if !net.is_empty() {
            q["net_name"] = json!(net);
        }
        run(&mut s, "schematic.wire", q);
    }
    let mut p = (**s.project()).clone();
    p.name = name.into();
    p.analyses = [(AnalysisId(1), a)].into();
    Session::new(p)
}
fn blinker(name: &str) -> Session {
    let parts: Parts = &[
        // It switches on, which starts the oscillation.
        ("V", "V1", "PULSE(0 5)", 0, 11, 0),
        ("R", "R1", "330", 9, 3, 0),
        ("LED", "D1", "red", 9, 8, 0),
        ("<2N3904", "Q1", "2N3904", 10, 18, 0),
        ("R", "R2", "47k", 14, 3, 0),
        ("C", "C1", "10u", 19, 12, 90),
        ("C", "C2", "10u", 19, 15, 90),
        ("R", "R3", "43k", 24, 3, 0),
        ("2N3904", "Q2", "2N3904", 28, 18, 0),
        ("LED", "D2", "green", 29, 8, 0),
        ("R", "R4", "330", 29, 3, 0),
        ("GND", "", "", 0, 22, 0),
    ];
    let wires: &[(&[(i64, i64)], &str)] = &[
        (&[(0, 9), (0, 0), (29, 0), (29, 1)], "supply"),
        (&[(9, 0), (9, 1)], ""),
        (&[(14, 0), (14, 1)], ""),
        (&[(24, 0), (24, 1)], ""),
        (&[(0, 13), (0, 22), (29, 22), (29, 20)], ""),
        (&[(9, 20), (9, 22)], ""),
        (&[(9, 5), (9, 6)], ""),
        (&[(29, 5), (29, 6)], ""),
        (&[(9, 10), (9, 16)], "red"),
        (&[(29, 10), (29, 16)], "green"),
        (&[(14, 5), (14, 18), (12, 18)], ""),
        (&[(24, 5), (24, 18), (26, 18)], ""),
        (&[(9, 12), (17, 12)], ""),
        (&[(21, 12), (24, 12)], ""),
        (&[(29, 15), (21, 15)], ""),
        (&[(17, 15), (14, 15)], ""),
    ];
    let a = Analysis::Transient {
        step: 2e-3,
        stop: 3.0,
        start: 0.0,
    };
    draw(name, parts, wires, a)
}
fn filter() -> Session {
    let parts: Parts = &[
        ("V", "V1", "DC 0 AC 1", 0, 12, 0),
        ("R", "R1", "10k", 5, 8, 90),
        ("R", "R2", "10k", 12, 8, 90),
        ("C", "C1", "22n", 14, 3, 90),
        ("C", "C2", "11n", 16, 12, 0),
        ("OPAMP", "U1", "OPAMP", 22, 9, 0),
        ("V", "V2", "5", 34, 5, 0),
        ("V", "V3", "5", 34, 13, 0),
        ("GND", "", "", 0, 17, 0),
        ("GND", "", "", 16, 17, 0),
        ("GND", "", "", 37, 10, 0),
    ];
    let wires: &[(&[(i64, i64)], &str)] = &[
        (&[(0, 10), (0, 8), (3, 8)], "in"),
        (&[(0, 14), (0, 17)], ""),
        (&[(7, 8), (10, 8)], ""),
        (&[(9, 8), (9, 3), (12, 3)], ""),
        (&[(14, 8), (18, 8)], ""),
        (&[(16, 8), (16, 10)], ""),
        (&[(16, 14), (16, 17)], ""),
        (&[(26, 9), (28, 9), (28, 3), (16, 3)], "out"),
        (&[(18, 10), (18, 16), (28, 16), (28, 9)], ""),
        (&[(22, 5), (22, 4)], "plus"),
        (&[(22, 13), (22, 14)], "minus"),
        (&[(34, 3), (34, 1), (37, 1)], "plus"),
        (&[(34, 7), (34, 11)], ""),
        (&[(34, 9), (37, 9), (37, 10)], ""),
        (&[(34, 15), (34, 17), (37, 17)], "minus"),
    ];
    let a = Analysis::Ac {
        points_per_decade: 50,
        from_hz: 10.0,
        to_hz: 100e3,
    };
    draw("Op-amp filter", parts, wires, a)
}
/// The blinker with its parts placed in the order of the schematic, routed, with ground on both sides.
fn board() -> Session {
    let mm = |x: f64, y: f64| json!({"x": (x * 1e6) as i64, "y": (y * 1e6) as i64});
    let mut s = blinker("Blinker board");
    run(&mut s, "board.update_from_schematic", json!({}));
    let size = json!({"width": 40_000_000, "height": 26_000_000});
    run(&mut s, "board.outline", size);
    for (name, x, y, deg) in [
        ("V1", 5.5, 13.0, 90),
        ("R1", 13.0, 8.0, 90),
        ("D1", 13.0, 13.0, 90),
        ("Q1", 13.0, 19.0, 0),
        ("R2", 18.0, 8.0, 90),
        ("C2", 21.5, 19.0, 0),
        ("C1", 21.5, 14.5, 0),
        ("R3", 25.0, 8.0, 90),
        ("Q2", 30.0, 19.0, 0),
        ("D2", 30.0, 13.0, 90),
        ("R4", 30.0, 8.0, 90),
    ] {
        let p = s.project().clone();
        let mut all = p.board.as_ref().unwrap().footprints.iter();
        let id = all.find(|f| f.1.designator == name).unwrap().0.0;
        let id = format!("{id:032x}");
        run(&mut s, "board.move", json!({"id": id, "to": mm(x, y)}));
        if deg != 0 {
            run(&mut s, "board.rotate", json!({"id": id}));
        }
    }
    for (x, y) in [(3.5, 3.5), (36.5, 3.5), (3.5, 22.5), (36.5, 22.5)] {
        let q = json!({"at": mm(x, y), "size": 3_200_000, "drill": 3_200_000});
        run(&mut s, "board.hole", q);
    }
    let text = json!({"Text": {"at": mm(20.0, 24.0), "text": "CircuitCraft", "height": 1_500_000, "rot": 0}});
    let q = json!({"layer": cc_model::F_SILK, "width": 200_000, "kind": text});
    run(&mut s, "board.shape", q);
    let routed = run(&mut s, "route.auto", json!({}));
    assert_eq!(routed["failed"], json!([]), "{routed}");
    for layer in [cc_model::F_CU, cc_model::B_CU] {
        run(&mut s, "pour.create", json!({"net": "0", "layer": layer}));
    }
    run(&mut s, "pour.fill", json!({}));
    run(
        &mut s,
        "pour.stitch",
        json!({"net": "0", "pitch": 6_000_000}),
    );
    run(&mut s, "pour.fill", json!({}));
    s
}
/// `cargo test -p cc-app --lib write_the_examples -- --ignored`
#[test]
#[ignore = "writes the files in src/shell/examples"]
fn write_the_examples() {
    let to = concat!(env!("CARGO_MANIFEST_DIR"), "/src/shell/examples");
    for (name, s) in [
        ("blinker", blinker("LED blinker")),
        ("filter", filter()),
        ("board", board()),
    ] {
        let dir = std::env::temp_dir().join(format!("cc-example-{name}-{}", std::process::id()));
        cc_model::io::save(s.project(), &dir).unwrap();
        let mut files = serde_json::Map::new();
        let folders = ["", "sheets", "parts"].map(|d| dir.join(d));
        for f in folders.iter().flat_map(|d| std::fs::read_dir(d).unwrap()) {
            let f = f.unwrap().path();
            if f.is_file() {
                let name = f.strip_prefix(&dir).unwrap().display().to_string();
                let text = std::fs::read_to_string(&f).unwrap();
                files.insert(name, serde_json::from_str(&text).unwrap());
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
        // One line per file keeps a change readable.
        let line = |(k, v): (&String, &Value)| format!("{}: {v}", json!(k));
        let lines: Vec<_> = files.iter().map(line).collect();
        let text = format!("{{\n{}\n}}\n", lines.join(",\n"));
        std::fs::write(Path::new(to).join(format!("{name}.json")), text).unwrap();
    }
}
#[test]
fn the_examples_open_and_pass_their_checks() {
    for (n, x) in ALL.iter().enumerate() {
        let dir = std::env::temp_dir().join(format!("cc-unpack-{n}-{}", std::process::id()));
        x.unpack(&dir).unwrap();
        let mut s = Session::new(cc_model::Project::default());
        run(&mut s, "project.open", json!({"path": dir}));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(s.project().name, x.title);
        assert_eq!(run(&mut s, "erc.run", json!({}))["findings"], json!([]));
        if x.workspace == 1 {
            assert_eq!(run(&mut s, "drc.run", json!({}))["findings"], json!([]));
        }
        if cc_spice::version().is_some() {
            let r = run(&mut s, "sim.run", json!({}));
            let curve = |net: &str| -> Vec<f64> {
                serde_json::from_value(r["vectors"][net].clone()).unwrap()
            };
            if n == 1 {
                // -3 dB near 1 kHz, 40 dB for each decade above.
                let (hz, gain) = (r["x"].as_array().unwrap(), curve("v(out)"));
                let near = |f: f64| hz.iter().position(|x| x.as_f64().unwrap() >= f).unwrap();
                assert!((0.65..0.8).contains(&gain[near(1000.0)]));
                assert!((0.005..0.02).contains(&gain[near(1e4)]), "{gain:?}");
            } else {
                // The red lamp goes on and off a few times in three seconds.
                let red = curve("v(red)");
                let flips = red.windows(2).filter(|w| (w[0] < 1.5) != (w[1] < 1.5));
                assert!((4..40).contains(&flips.count()), "{}", x.title);
            }
        }
    }
}
