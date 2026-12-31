mod edits;
mod routing;
mod units;
use super::*;
use cc_model::*;
use serde_json::json;
use std::collections::BTreeSet;

fn session() -> Session {
    let pin = |n: &str, x| Pin {
        unit: 0,
        hidden: false,
        number: n.into(),
        name: n.into(),
        at: Pt::new(x, 0),
        dir: Angle(0),
        kind: PinKind::Passive,
    };
    let part = Part {
        name: "TestR".into(),
        prefix: "R".into(),
        pins: vec![pin("1", -2_540_000), pin("2", 2_540_000)],
        ..Default::default()
    };
    let mut p = Project::default();
    p.parts.insert(PartId::new(), part);
    Session::new(p)
}
fn place(s: &mut Session, x: i64, y: i64) -> Value {
    s.execute(
        "schematic.place",
        &json!({"part":"TestR","at":{"x":x,"y":y}}),
    )
    .unwrap()
}
#[test]
fn every_command_is_wired_and_schema_valid() {
    for c in commands() {
        let v: Value = serde_json::from_str(c.input).unwrap();
        assert_eq!(v["additionalProperties"], false, "{}", c.id);
        let e = session().execute(c.id, &json!({"bogus": 1})).unwrap_err();
        assert_eq!(e.code, "invalid_params", "{}", c.id);
        assert_eq!(e.field.as_deref(), Some("bogus"), "{}", c.id);
    }
}
#[test]
fn pins_join_nets_by_name() {
    let mut s = Session::new(Project::default());
    let mut run = |id: &str, v: Value| s.execute(id, &v);
    let at = |x: i64, y: i64| json!({"x": x * 1_270_000, "y": y * 1_270_000});
    for (d, x) in [("R1", 0), ("R2", 10)] {
        run(
            "schematic.place",
            json!({"part": "R", "designator": d, "at": at(x, 0)}),
        )
        .unwrap();
    }
    let r = run(
        "schematic.net",
        json!({"name": "mid", "pins": ["R1.2", "R2.1"]}),
    )
    .unwrap();
    assert_eq!(
        (&r["pins_on_net"], &r["wires_added"]),
        (&json!(2), &json!(2))
    );
    let r = run("schematic.net", json!({"name": "GND", "pins": ["R2.2"]})).unwrap();
    assert_eq!((&r["net"], &r["pins_on_net"]), (&json!("0"), &json!(2)));
    run("schematic.no_connect", json!({"pins": ["R1.1"]})).unwrap();
    // Again is no change; another net is refused, and nothing is left of the pins before it.
    let r = run("schematic.net", json!({"name": "mid", "pins": ["R1.2"]})).unwrap();
    assert_eq!(r["wires_added"], 0);
    let e = run(
        "schematic.net",
        json!({"name": "x", "pins": ["R1.1", "R1.2"]}),
    )
    .unwrap_err();
    assert!(
        e.message.contains("already connected to mid"),
        "{}",
        e.message
    );
    let e = run("schematic.net", json!({"name": "x", "pins": ["R1.7"]})).unwrap_err();
    assert!(e.message.contains("it has: 1"), "{}", e.message);
    // The pin of a neighbour in the way makes the wire shorter; it never joins it.
    run(
        "schematic.place",
        json!({"part": "R", "designator": "R3", "at": at(0, -6)}),
    )
    .unwrap();
    run("schematic.net", json!({"name": "top", "pins": ["R1.1"]})).unwrap();
    let nets = run("net.list", json!({})).unwrap();
    let own = |n: &str| {
        let all = nets["nets"].as_array().unwrap().iter();
        all.clone().find(|x| x["name"] == n).unwrap()["pins"].clone()
    };
    assert_eq!(own("top"), json!(["R1.1"]));
    assert!(
        s.project()
            .sheets
            .values()
            .all(|s| s.no_connects.is_empty())
    );
}
#[test]
fn a_swapped_part_keeps_its_nets() {
    let mut s = Session::new(Project::default());
    let mut run = |id: &str, v: Value| s.execute(id, &v);
    let at = |x: i64, y: i64| json!({"x": x * 1_270_000, "y": y * 1_270_000});
    let pin = |n: &str, name: &str, y: i64| json!({"number": n, "name": name, "at": at(-4, y), "dir": 180_000, "kind": "Passive"});
    for (name, pins) in [
        (
            "Old",
            vec![
                pin("1", "VIN", 0),
                pin("2", "GND", 2),
                pin("3", "VOUT", 4),
                pin("4", "NC", 6),
            ],
        ),
        (
            "New",
            vec![pin("1", "GND", 0), pin("2", "VO", 2), pin("3", "VIN", 4)],
        ),
    ] {
        let part = json!({"name": name, "prefix": "U", "pins": pins, "drawings": [], "fields": {}});
        run("library.part_save", json!({"part": part})).unwrap();
    }
    run("schematic.place", json!({"part": "Old", "at": at(0, 0)})).unwrap();
    run(
        "schematic.place",
        json!({"part": "R", "designator": "R1", "at": at(20, 0)}),
    )
    .unwrap();
    for (net, pins) in [("IN", ["U1.VIN", "R1.1"]), ("OUT", ["U1.VOUT", "R1.2"])] {
        run("schematic.net", json!({"name": net, "pins": pins})).unwrap();
    }
    run("schematic.net", json!({"name": "GND", "pins": ["U1.GND"]})).unwrap();
    run("schematic.no_connect", json!({"at": at(-4, 6)})).unwrap();
    let e = run(
        "schematic.swap",
        json!({"id": "U1", "part": "New", "nets": {"VX": "OUT"}}),
    )
    .unwrap_err();
    assert!(
        e.message.contains("no pin VX") && e.message.contains("2 VO"),
        "{}",
        e.message
    );
    let r = run(
        "schematic.swap",
        json!({"id": "U1", "part": "New", "nets": {"VO": "OUT"}}),
    )
    .unwrap();
    assert_eq!(
        (&r["designator"], &r["open_pins"]),
        (&json!("U1"), &Value::Null)
    );
    let nets = run("net.list", json!({})).unwrap();
    let mut got: Vec<(String, Vec<String>)> =
        serde_json::from_value::<Vec<Value>>(nets["nets"].clone())
            .unwrap()
            .iter()
            .map(|n| {
                (
                    n["name"].as_str().unwrap().into(),
                    serde_json::from_value(n["pins"].clone()).unwrap(),
                )
            })
            .collect();
    for n in &mut got {
        n.1.retain(|p| !p.starts_with('#'));
        n.1.sort();
    }
    got.sort();
    let want = [
        ("0", vec!["U1.1"]),
        ("IN", vec!["R1.1", "U1.3"]),
        ("OUT", vec!["R1.2", "U1.2"]),
    ];
    assert_eq!(json!(got), json!(want));
    let p = s.project();
    let sheet = &p.sheets[&p.root];
    // Nothing of the old part is left lying around.
    assert_eq!(
        (
            sheet.wires.len(),
            sheet.no_connects.len(),
            sheet.symbols.len()
        ),
        (5, 0, 3)
    );
}
#[test]
fn a_pour_over_the_board_follows_the_outline() {
    let mut s = Session::new(cc_model::samples::divider());
    s.execute("pour.create", &json!({"net": "GND", "layer": 31}))
        .unwrap();
    s.execute(
        "board.outline",
        &json!({"width": 70_000_000, "height": 60_000_000}),
    )
    .unwrap();
    let b = s.project().board.clone().unwrap();
    let far = b
        .zones
        .values()
        .next()
        .unwrap()
        .outline
        .iter()
        .max()
        .unwrap();
    assert_eq!(*far, Pt::new(70_000_000, 60_000_000));
}
#[test]
fn names_stand_for_ids() {
    let mut s = Session::new(cc_model::samples::divider());
    s.execute(
        "schematic.set_field",
        &json!({"id": "R2", "key": "value", "value": "7k"}),
    )
    .unwrap();
    s.execute("board.move", &json!({"id": "R2", "to": {"x": 7, "y": 7}}))
        .unwrap();
    let p = s.project().clone();
    assert!(
        p.symbols()
            .any(|x| x.1.designator == "R2" && x.1.fields["value"] == "7k")
    );
    let b = p.board.as_ref().unwrap();
    assert!(
        b.footprints
            .values()
            .any(|f| f.designator == "R2" && f.at == Pt::new(7, 7))
    );
    s.execute("edit.delete", &json!({"items": [{"Symbol": "R2"}]}))
        .unwrap();
    // C1 is also a hex number: it must not be taken for an id.
    for (id, v) in [
        ("schematic.rotate", json!({"id": "C1"})),
        ("board.flip", json!({"id": "C1"})),
        ("edit.delete", json!({"items": [{"Symbol": "C1"}]})),
        (
            "schematic.place",
            json!({"part": "R", "at": {"x": 0, "y": 0}, "sheet": "C1"}),
        ),
    ] {
        let e = s.execute(id, &v).unwrap_err();
        assert!(
            e.message.ends_with("is called C1") || e.message.contains("called C1;"),
            "{}",
            e.message
        );
    }
    s.execute(
        "schematic.place",
        &json!({"part": "R", "at": {"x": 0, "y": 0}, "sheet": "Main"}),
    )
    .unwrap();
    let e = s
        .execute(
            "schematic.place",
            &json!({"part": "R", "at": {"x": 0, "y": 0}, "rot": 90}),
        )
        .unwrap_err();
    assert_eq!(e.field.as_deref(), Some("rot"));
}
#[test]
fn pictures_and_open_connections() {
    let mut s = Session::new(cc_model::samples::divider());
    let r = s.execute("drc.run", &json!({})).unwrap();
    assert!(r["unrouted"].as_u64().unwrap() > 0 && !r["unrouted_first"].is_null());
    let v = s.execute("view.svg", &json!({"what": "board"})).unwrap();
    assert!(
        v["svg"].as_str().unwrap().starts_with("<svg")
            && v["notes"][0].as_str().unwrap().contains("not routed")
    );
    s.execute(
        "schematic.place",
        &json!({"part": "R", "designator": "<\"&", "at": {"x": 0, "y": 63500000}}),
    )
    .unwrap();
    let v = s
        .execute("view.svg", &json!({"what": "schematic", "sheet": "Main"}))
        .unwrap();
    // Text is drawn, so a name cannot put markup into the picture.
    assert!(
        !v["svg"].as_str().unwrap().contains("<\"&") && !v["marks"].as_array().unwrap().is_empty()
    );
    let e = s
        .execute("view.svg", &json!({"what": "board", "layers": [7]}))
        .unwrap_err();
    assert!(e.message.contains("no layer 7"));
}
#[test]
fn error_leaves_project_alone() {
    let mut s = session();
    let before = s.project().clone();
    let bad = json!({"part":"TestR","at":{"x":0,"y":0},"sheet":"ff"});
    assert!(s.execute("schematic.place", &bad).is_err());
    assert!(Arc::ptr_eq(&before, s.project()));
    assert!(!s.can_undo() && s.revision() == 0);
}
#[test]
fn place_undo_redo() {
    let mut s = session();
    assert_eq!(place(&mut s, 0, 0)["designator"], "R1");
    assert_eq!(place(&mut s, 0, 10_160_000)["designator"], "R2");
    let after = s.project().clone();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.project().sheets[&s.project().root].symbols.len(), 1);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(&after, s.project());
    s.execute("edit.undo", &json!({})).unwrap();
    place(&mut s, 0, 0);
    assert!(!s.can_redo());
}
#[test]
fn batch_is_atomic_and_one_step() {
    let mut s = session();
    let ok = (
        "schematic.place".to_string(),
        json!({"part":"TestR","at":{"x":0,"y":0}}),
    );
    let before = s.project().clone();
    assert!(s.batch(&[ok.clone(), ("nope".into(), json!({}))]).is_err());
    assert!(Arc::ptr_eq(&before, s.project()) && !s.can_undo());
    s.batch(&[ok.clone(), ok]).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(&before, s.project());
    assert!(!s.can_undo());
}
#[test]
fn wire_follows_moved_symbol() {
    let mut s = session();
    let r1 = place(&mut s, 0, 0);
    place(&mut s, 0, 10_160_000);
    s.execute("schematic.connect", &json!({"from":"R1.2","to":"R2.2"}))
        .unwrap();
    s.execute(
        "schematic.move",
        &json!({"id":r1["id"],"to":{"x":12_700_000,"y":0}}),
    )
    .unwrap();
    let p = s.project();
    let w = p.sheets[&p.root].wires.values().next().unwrap();
    assert_eq!(w.path.first(), Some(&Pt::new(15_240_000, 0)));
    assert_eq!(w.path.last(), Some(&Pt::new(2_540_000, 10_160_000)));
}
#[test]
fn new_project_has_usable_board() {
    let mut s = session();
    for (c, p) in [
        ("project.new", json!({})),
        (
            "board.outline",
            json!({"width":50_000_000,"height":30_000_000}),
        ),
        (
            "route.track",
            json!({"layer":0,"path":[{"x":0,"y":0},{"x":5,"y":0}]}),
        ),
        ("schematic.junction", json!({"at":{"x":0,"y":0}})),
    ] {
        s.execute(c, &p).unwrap();
    }
}
#[test]
fn sample_runs_end_to_end() {
    let mut s = session();
    s.execute("project.sample", &json!({})).unwrap();
    for c in [
        "net.list",
        "erc.run",
        "board.update_from_schematic",
        "route.auto",
        "drc.run",
        "sim.deck",
        "export.bom",
        "project.inspect",
    ] {
        let out = s.execute(c, &json!({})).unwrap();
        println!("{c}: {:.300}", out.to_string());
    }
    s.execute("pour.create", &json!({"net":"0","layer":31}))
        .unwrap();
    s.execute("pour.fill", &json!({})).unwrap();
    let b = s.project().board.as_ref().unwrap();
    assert!(
        b.zones
            .values()
            .all(|z| z.filled_at == Some(s.revision()) && !z.fill.is_empty())
    );
}

#[test]
fn files_stay_in_roots_and_never_silently_overwrite() {
    let dir = std::env::temp_dir().join(format!("cc-engine-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("in")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc", dir.join("in/link")).unwrap();
    let access = Access {
        roots: Some(vec![dir.join("in")]),
        ..Default::default()
    };
    let mut s = Session::new(samples::divider());
    let mut save = |p: &str, over: bool| {
        let v = json!({"path": dir.join(p), "overwrite": over});
        s.execute_with("project.save", &v, &access)
            .map_err(|e| e.code)
    };
    let link = cfg!(unix).then_some("in/link/x");
    for bad in ["out", "in/../out", "in/new/../../out"]
        .into_iter()
        .chain(link)
    {
        assert_eq!(save(bad, false), Err("outside_allowed".into()), "{bad}");
    }
    assert!(save("in/p", false).is_ok());
    assert_eq!(save("in/p", false), Err("exists".into()));
    assert!(save("in/p", true).is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        effect("project.save", &json!({"overwrite": true})),
        Some(Effect::Destructive)
    );
}
#[test]
fn copper_edits_expire_fills() {
    let mut s = Session::new(samples::divider());
    s.execute("pour.create", &json!({"net": "0", "layer": 31}))
        .unwrap();
    let fresh = |s: &Session| {
        let b = s.project().board.as_ref().unwrap();
        b.zones.values().all(|z| z.filled_at.is_some())
    };
    s.execute("pour.fill", &json!({})).unwrap();
    s.execute("schematic.junction", &json!({"at": {"x": 0, "y": 0}}))
        .unwrap();
    assert!(fresh(&s), "a schematic edit must not expire fills");
    s.execute(
        "route.via",
        &json!({"at": {"x": 5_000_000, "y": 5_000_000}}),
    )
    .unwrap();
    assert!(!fresh(&s));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(fresh(&s));
}
#[test]
fn cancel_leaves_project_alone() {
    let mut s = Session::new(samples::divider());
    let access = Access::default();
    access.cancel.cancel();
    for id in ["route.auto", "sim.run"] {
        let e = s.execute_with(id, &json!({}), &access).unwrap_err();
        assert_eq!(e.code, "cancelled", "{id}");
    }
    assert_eq!(s.revision(), 0);
}
fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e:?}"))
}
/// The command fails with this code and field, and the project stays as it was.
fn refuse(s: &mut Session, id: &str, p: Value, code: &str, field: Option<&str>) {
    let (before, rev) = (s.project().clone(), s.revision());
    let e = s.execute(id, &p).expect_err(&format!("{id} {p}"));
    assert_eq!((e.code.as_str(), e.field.as_deref()), (code, field), "{p}");
    assert!(
        Arc::ptr_eq(&before, s.project()) && rev == s.revision(),
        "{id}"
    );
}
const BAD: &str = "invalid_params";
const NONE: &str = "00000000000000000000000000000999";
fn pt(x: i64, y: i64) -> Value {
    json!({"x": x, "y": y})
}
fn net_of<'a>(nets: &'a Value, pin: &str) -> &'a Value {
    let has = |n: &&Value| n["pins"].as_array().unwrap().contains(&json!(pin));
    let all = nets["nets"].as_array().unwrap();
    all.iter().find(has).unwrap()
}
fn update(p: &mut Value, key: &str, v: Value) -> Value {
    p[key] = v;
    p.clone()
}

#[test]
fn child_sheets_ports_and_no_connects() {
    let mut s = Session::new(samples::divider());
    let root = String::from(s.project().root);
    for (p, field) in [
        (json!({"name": " ", "at": pt(0, 0)}), "name"),
        (json!({"name": "Main", "at": pt(0, 0)}), "name"),
        (json!({"name": "a/b", "at": pt(0, 0)}), "name"),
        (
            json!({"name": "A", "at": pt(0, 0), "size": pt(0, 5)}),
            "size",
        ),
    ] {
        refuse(&mut s, "schematic.sheet_add", p, BAD, Some(field));
    }
    let far = json!({"name": "A", "at": pt(2_000_000_000, 0)});
    refuse(&mut s, "schematic.sheet_add", far, BAD, None);
    let lost = json!({"name": "A", "at": pt(0, 0), "parent": NONE});
    refuse(&mut s, "schematic.sheet_add", lost, "not_found", None);

    let add = json!({"name": "Amp", "at": pt(0, 0), "size": pt(100, 50)});
    let a = run(&mut s, "schematic.sheet_add", add)["id"].clone();
    let deep = json!({"name": "Deep", "at": pt(0, 0), "parent": a});
    let b = run(&mut s, "schematic.sheet_add", deep)["id"].clone();
    let port =
        |sheet: &Value, name: &str, x, y| json!({"sheet": sheet, "name": name, "at": pt(x, y)});
    run(&mut s, "schematic.sheet_port", port(&a, "in", 0, 20));
    run(&mut s, "schematic.sheet_port", port(&a, "out", 100, 50));
    for (p, code, field) in [
        (port(&a, "in", 100, 0), BAD, Some("name")),
        (port(&a, "", 100, 0), BAD, Some("name")),
        (port(&a, "x/y", 100, 0), BAD, Some("name")),
        (port(&a, "mid", 50, 20), BAD, Some("at")),
        (port(&a, "off", 0, 51), BAD, Some("at")),
        (port(&a, "same", 0, 20), BAD, Some("at")),
        (port(&json!(root), "in", 0, 0), "not_found", None),
        (port(&json!(NONE), "in", 0, 0), "not_found", None),
    ] {
        refuse(&mut s, "schematic.sheet_port", p, code, field);
    }
    for c in ["schematic.no_connect", "schematic.junction"] {
        run(&mut s, c, json!({"at": pt(7, 7), "sheet": a}));
        let rev = s.revision();
        run(&mut s, c, json!({"at": pt(7, 7), "sheet": a}));
        assert_eq!(rev, s.revision(), "the same mark twice is no change");
        let lost = json!({"at": pt(7, 7), "sheet": NONE});
        refuse(&mut s, c, lost, "not_found", None);
    }
    let seen = run(&mut s, "project.inspect", json!({}));
    let sheets = seen["sheets"].as_array().unwrap();
    let find = |id: &Value| sheets.iter().find(|x| x["id"] == *id).unwrap();
    assert_eq!(find(&a)["no_connects"], json!([pt(7, 7)]));
    assert_eq!(find(&json!(root))["children"][0]["ports"][0][0], "in");

    // Deleting the box takes the whole subtree; undo brings it back.
    let wrong = json!({"items": [{"Sheet": [root, b]}]});
    refuse(&mut s, "edit.delete", wrong, "not_found", Some("items"));
    run(
        &mut s,
        "edit.delete",
        json!({"items": [{"Sheet": [root, a]}]}),
    );
    let p = s.project();
    assert!(p.sheets.len() == 1 && p.sheets[&p.root].children.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.project().sheets.len(), 3);
}

/// Root: V1 and ground. Child "Load": R2 to ground, on the port "in".
#[test]
fn two_level_project_reaches_the_board() {
    let mut s = Session::new(Project::default());
    let g = |x: i64, y: i64| pt(x * 1_270_000, y * 1_270_000);
    run(&mut s, "project.new", json!({}));
    let add = json!({"name": "Load", "at": g(10, -10), "size": g(10, 10)});
    let load = run(&mut s, "schematic.sheet_add", add)["id"].clone();
    run(
        &mut s,
        "schematic.sheet_port",
        json!({"sheet": load, "name": "in", "at": g(10, -4)}),
    );
    let place = |part: &str, d: &str, at: Value, sheet: Option<&Value>| {
        let mut p = json!({"part": part, "designator": d, "at": at});
        if let Some(x) = sheet {
            p["sheet"] = x.clone();
        }
        p
    };
    for p in [
        place("V", "V1", g(0, 0), None),
        place("GND", "#PWR1", g(0, 4), None),
        place("R", "R1", g(0, 0), Some(&load)),
        place("R", "R2", g(0, 10), Some(&load)),
        place("GND", "#PWR2", g(0, 14), Some(&load)),
    ] {
        run(&mut s, "schematic.place", p);
    }
    for (a, b) in [("V1.2", "#PWR1.1"), ("R1.2", "R2.1"), ("R2.2", "#PWR2.1")] {
        run(&mut s, "schematic.connect", json!({"from": a, "to": b}));
    }
    let up = json!({"path": [g(0, -2), g(0, -4), g(10, -4)], "net_name": "vin"});
    run(&mut s, "schematic.wire", up);
    let down = json!({"path": [g(0, -2), g(0, -4)], "net_name": "in", "sheet": load});
    let port_wire = run(&mut s, "schematic.wire", down)["id"].clone();
    let mid = json!({"path": [g(0, 5), g(4, 5)], "net_name": "mid", "sheet": load});
    run(&mut s, "schematic.wire", mid);

    run(&mut s, "board.update_from_schematic", json!({}));
    let nets = run(&mut s, "net.list", json!({}));
    let vin = net_of(&nets, "V1.1");
    assert_eq!(vin["name"], "vin");
    assert!(vin["pins"].as_array().unwrap().contains(&json!("R1.1")));
    assert_eq!(net_of(&nets, "R2.1")["name"], "Load/mid");
    let b = s.project().board.clone().unwrap();
    let on = |d: &str, pin: &str| {
        let f = b.footprints.values().find(|f| f.designator == d).unwrap();
        f.nets[pin].0.clone()
    };
    assert_eq!((on("V1", "1"), on("R1", "1")), ("vin".into(), "vin".into()));
    assert_eq!(on("R1", "2"), "Load/mid");
    assert_eq!((on("V1", "2"), on("R2", "2")), ("0".into(), "0".into()));

    // A rename that would cut the port is refused; clearing first is the way to say so.
    let rename = |n: &str| json!({"sheet": load, "wire": port_wire, "name": n});
    refuse(&mut s, "net.rename", rename("other"), BAD, Some("name"));
    run(&mut s, "net.rename", rename(""));
    run(&mut s, "net.rename", rename("other"));
    let nets = run(&mut s, "net.list", json!({}));
    assert_eq!(net_of(&nets, "R1.1")["name"], "Load/other");
}

#[test]
fn net_rename_changes_every_label_of_the_net() {
    let mut s = Session::new(samples::divider());
    let root = s.project().root;
    let wire = |n: u128| String::from(WireId(n));
    let q = |w: String, n: &str| json!({"sheet": root, "wire": w, "name": n});
    // Wire 3 has no label of its own; the net's label sits on wire 2.
    run(&mut s, "net.rename", q(wire(3), " mid "));
    let label = |s: &Session, n| {
        let w = &s.project().sheets[&root].wires[&WireId(n)];
        w.net_name.clone().unwrap_or_default()
    };
    assert_eq!(
        (label(&s, 2), label(&s, 3)),
        ("mid".to_string(), "mid".to_string())
    );
    assert_eq!(label(&s, 1), "in");
    run(&mut s, "net.rename", q(wire(3), ""));
    assert_eq!(
        (label(&s, 2), label(&s, 3)),
        ("mid".to_string(), String::new())
    );
    refuse(&mut s, "net.rename", q(wire(1), "a\nb"), BAD, Some("name"));
    refuse(&mut s, "net.rename", q(wire(99), "a"), "not_found", None);
    let lost = json!({"sheet": NONE, "wire": wire(1), "name": "a"});
    refuse(&mut s, "net.rename", lost, "not_found", None);
}

#[test]
fn rules_and_classes_are_checked() {
    let mut s = Session::new(samples::divider());
    let limits = json!({"clearance": 200_000, "width": [100, 200, 300], "via": [600, 300],
        "annular": 0, "pair_gap": 150, "length": [5, 5]});
    let bad_limits = [
        ("clearance", json!(-1)),
        ("width", json!([200, 100, 300])),
        ("width", json!([100, 300, 200])),
        ("width", json!([0, 100, 200])),
        ("via", json!([300, 300])),
        ("via", json!([300, 0])),
        ("annular", json!(-1)),
        ("pair_gap", json!(0)),
        ("length", json!([6, 5])),
        ("length", json!([-1, 5])),
    ];
    let rule = json!({"name": "Pair", "scope": {"Pair": ["in", "out"]}, "limits": limits});
    let class = json!({"name": "Power", "nets": ["in"], "limits": limits});
    for (kind, good, field, wrong) in [
        (
            "rule",
            rule,
            "scope",
            vec![
                json!({"Pair": ["in", "in"]}),
                json!({"Net": " "}),
                json!({"Area": [pt(0, 0), pt(1, 1), pt(0, 0)]}),
            ],
        ),
        ("class", class, "nets", vec![json!(["a", "a"]), json!([""])]),
    ] {
        let (set, del) = (format!("{kind}.set"), format!("{kind}.delete"));
        let id = run(&mut s, &set, good.clone())["id"].clone();
        assert_ne!(id, json!("0".repeat(32)));
        refuse(&mut s, &set, good.clone(), BAD, Some("name"));
        let own = update(&mut good.clone(), "id", id.clone());
        assert_eq!(run(&mut s, &set, own)["id"], id);
        let lost = update(&mut good.clone(), "id", json!(NONE));
        refuse(&mut s, &set, lost, "not_found", None);
        let mut other = update(&mut good.clone(), "name", json!(""));
        refuse(&mut s, &set, other.clone(), BAD, Some("name"));
        other["name"] = json!("Other");
        for w in wrong {
            let p = update(&mut other.clone(), field, w);
            refuse(&mut s, &set, p, BAD, Some(field));
        }
        for (key, v) in &bad_limits {
            let mut p = other.clone();
            p["limits"][key] = v.clone();
            refuse(&mut s, &set, p, BAD, Some(&format!("limits.{key}")));
        }
        let mut typo = other.clone();
        typo["limits"]["clearence"] = json!(1);
        refuse(&mut s, &set, typo, BAD, Some("clearence"));
        run(&mut s, &del, json!({"id": id}));
        refuse(&mut s, &del, json!({"id": id}), "not_found", None);
    }
    assert!(s.project().rules.is_empty() && s.project().classes.is_empty());
}

#[test]
fn hand_routing_checks_its_input() {
    let mut s = Session::new(samples::divider());
    let path = json!([pt(17_000_000, 20_000_000), pt(25_000_000, 20_000_000)]);
    let push = |net: &str, layer: u16| json!({"layer": layer, "net": net, "path": path});
    refuse(&mut s, "route.push", push("nope", 0), BAD, Some("net"));
    refuse(&mut s, "route.push", push("in", 44), BAD, Some("layer"));
    let thin = update(&mut push("in", 0), "width", json!(0));
    refuse(&mut s, "route.push", thin, BAD, Some("width"));
    let dot = json!({"layer": 0, "path": [pt(1, 1), pt(1, 1)]});
    refuse(&mut s, "route.push", dot, BAD, Some("path"));
    let pair = |a: &str, b: &str| json!({"a": a, "b": b, "layer": 0, "path": path});
    refuse(&mut s, "route.pair", pair("in", "in"), BAD, Some("b"));
    refuse(&mut s, "route.pair", pair("nope", "in"), BAD, Some("a"));
    refuse(&mut s, "route.pair", pair("in", "nope"), BAD, Some("b"));
    let tune = |net: &str, l: i64| json!({"net": net, "length": l});
    refuse(&mut s, "route.tune", tune("in", 0), BAD, Some("length"));
    refuse(&mut s, "route.tune", tune("nope", 5), BAD, Some("net"));
    // Nothing is routed yet, so there is nothing to lengthen.
    let e = s
        .execute("route.tune", &tune("in", 90_000_000))
        .unwrap_err();
    assert_eq!(e.code, "no_route");
}
#[test]
fn hand_routing_applies_the_edit_in_one_step() {
    let mut s = Session::new(samples::divider());
    let path = json!([pt(5_000_000, 22_000_000), pt(30_000_000, 22_000_000)]);
    let count = |s: &Session| s.project().board.as_ref().unwrap().tracks.len();
    let out = run(&mut s, "route.push", json!({"layer": 0, "path": path}));
    assert_eq!(out["ids"].as_array().unwrap().len(), count(&s));
    assert_eq!(out["moved"], 0);
    run(&mut s, "edit.undo", json!({}));
    assert!(count(&s) == 0 && !s.can_undo());
    let pair = json!({"a": "in", "b": "out", "layer": 31, "path": path});
    let out = run(&mut s, "route.pair", pair);
    assert_eq!(out["ids"].as_array().unwrap().len(), count(&s));
    assert!(count(&s) >= 2);
    let want = 40_000_000;
    let out = run(&mut s, "route.tune", json!({"net": "in", "length": want}));
    let got = out["length"].as_i64().unwrap();
    assert!((got - want).abs() <= 100_000, "{got}");
}

#[test]
fn saving_a_part_moves_its_wires_but_not_the_board() {
    let mut s = Session::new(samples::divider());
    let old = s.project().clone();
    let id = samples::part_id("R");
    let mut part = serde_json::to_value(&old.parts[&id]).unwrap();
    let save = |part: &Value| json!({"id": id, "part": part});
    for (key, v, field) in [
        ("name", json!(""), "part.name"),
        ("name", json!("GND"), "part.name"),
        ("prefix", json!(" "), "part.prefix"),
        (
            "pins",
            json!([part["pins"][0], part["pins"][0]]),
            "part.pins",
        ),
    ] {
        let p = save(&update(&mut part.clone(), key, v));
        refuse(&mut s, "library.part_save", p, BAD, Some(field));
    }
    let mut flat = part.clone();
    flat["footprint"]["pads"][0]["size"] = pt(0, 5);
    refuse(
        &mut s,
        "library.part_save",
        save(&flat),
        BAD,
        Some("part.footprint"),
    );
    let lost = json!({"id": NONE, "part": part});
    refuse(&mut s, "library.part_save", lost, "not_found", None);
    let copy = json!({"part": part});
    refuse(&mut s, "library.part_save", copy, BAD, Some("part.name"));

    // R2 sits at (14, 0) grid units without rotation: pin 1 moves from y -2 to y -3.
    let g = 1_270_000;
    part["pins"][0]["at"] = pt(0, -3 * g);
    part["footprint"]["name"] = json!("R_big");
    run(&mut s, "library.part_save", save(&part));
    let p = s.project();
    assert_eq!(p.board, old.board);
    assert_eq!(
        p.sheets[&p.root].symbols, old.sheets[&old.root].symbols,
        "symbols stay as they were"
    );
    let w = &p.sheets[&p.root].wires[&WireId(2)];
    assert_eq!(w.path.last(), Some(&Pt::new(14 * g, -3 * g)));
    let (a, b) = (cc_net::extract(&old).0, cc_net::extract(p).0);
    assert_eq!(a, b, "the same pins stay connected");
    run(&mut s, "board.update_from_schematic", json!({}));
    let board = s.project().board.clone().unwrap();
    assert_ne!(Some(&board), old.board.as_ref());

    // A pin that is gone lets its wire go.
    part["pins"].as_array_mut().unwrap().remove(0);
    run(&mut s, "library.part_save", save(&part));
    let p = s.project();
    assert_eq!(p.sheets[&p.root].wires[&WireId(2)].to, None);
    part["name"] = json!("R copy");
    let new = run(&mut s, "library.part_save", json!({"part": part}));
    let place = json!({"part": new["id"], "at": pt(0, 0)});
    run(&mut s, "schematic.place", place);
}

#[test]
fn moving_a_symbol_keeps_every_connection() {
    let old = samples::divider();
    let pins =
        |p: &Project| -> Vec<_> { cc_net::extract(p).0.into_iter().map(|n| n.pins).collect() };
    for (id, symbol) in &old.sheets[&old.root].symbols {
        for (dx, dy) in [(1, 0), (0, 1), (3, 0), (0, -1), (-1, 2)] {
            let mut s = Session::new(old.clone());
            let to = symbol.at + Pt::new(dx * 1_270_000, dy * 1_270_000);
            run(&mut s, "schematic.move", json!({"id": id, "to": to}));
            let name = &symbol.designator;
            assert_eq!(pins(&old), pins(s.project()), "{name} by {dx}, {dy}");
        }
    }
}

#[test]
fn sheet_boxes_move_with_their_ports() {
    let mut s = Session::new(samples::divider());
    let pt = |x: i64, y: i64| json!({"x": x, "y": y});
    let add = json!({"name": "Amp", "at": pt(0, 0), "size": pt(100, 50)});
    let id = run(&mut s, "schematic.sheet_add", add)["id"].clone();
    for (name, x, y) in [("in", 0, 20), ("out", 100, 30)] {
        run(
            &mut s,
            "schematic.sheet_port",
            json!({"sheet": id, "name": name, "at": pt(x, y)}),
        );
    }
    let edit = json!({"sheet": id, "name": "Gain", "at": pt(10, 10), "size": pt(200, 40)});
    run(&mut s, "schematic.sheet_set", edit);
    let boxed = |s: &Session| s.project().sheets[&s.project().root].children[0].clone();
    let r = boxed(&s);
    let ports: Vec<_> = r
        .ports
        .iter()
        .map(|(n, p)| (n.as_str(), p.x.0, p.y.0))
        .collect();
    assert_eq!(ports, [("in", 10, 30), ("out", 210, 40)]);
    assert_eq!(s.project().sheets[&r.sheet].name, "Gain");
    let small = json!({"sheet": id, "size": pt(200, 25)});
    refuse(&mut s, "schematic.sheet_set", small, BAD, Some("size"));
    run(
        &mut s,
        "schematic.port_delete",
        json!({"sheet": id, "name": "in"}),
    );
    assert_eq!(boxed(&s).ports.len(), 1);
    let gone = json!({"sheet": id, "name": "in"});
    refuse(&mut s, "schematic.port_delete", gone, "not_found", None);
    run(&mut s, "schematic.no_connect", json!({"at": pt(7, 7)}));
    run(&mut s, "schematic.unmark", json!({"at": pt(7, 7)}));
    refuse(
        &mut s,
        "schematic.unmark",
        json!({"at": pt(7, 7)}),
        "not_found",
        None,
    );
}

#[test]
fn connect_never_joins_a_third_net() {
    // A tall wall of pins between the two parts leaves no clear path.
    let mut s = session();
    let g = 1_270_000;
    place(&mut s, 0, 0);
    place(&mut s, 60 * g, 0);
    run(
        &mut s,
        "schematic.connect",
        json!({"from": "R1.2", "to": "R2.1"}),
    );
    run(&mut s, "edit.undo", json!({}));
    place(&mut s, 30 * g, 30 * g);
    let wall = json!([{"x": 28 * g, "y": -30 * g}, {"x": 28 * g, "y": 30 * g}]);
    run(&mut s, "schematic.wire", json!({"path": wall}));
    let marks: Vec<_> = (-30..30).collect();
    for y in marks {
        run(
            &mut s,
            "schematic.junction",
            json!({"at": {"x": 28 * g, "y": y * g}}),
        );
    }
    let ask = json!({"from": "R1.2", "to": "R2.1"});
    refuse(&mut s, "schematic.connect", ask, "blocked", None);
}

#[test]
fn moving_a_part_reports_lost_connections() {
    let mut s = session();
    let g = 1_270_000;
    let id = place(&mut s, 0, 0)["id"].clone();
    // The second part touches the first one pin to pin, without a wire.
    place(&mut s, 4 * g, 0);
    let stay = run(
        &mut s,
        "schematic.move",
        json!({"id": id, "to": {"x": 0, "y": 0}}),
    );
    assert_eq!(stay, json!({}));
    let away = run(
        &mut s,
        "schematic.move",
        json!({"id": id, "to": {"x": 0, "y": 20 * g}}),
    );
    let lost = away["disconnected"][0].as_str().unwrap();
    assert!(lost.starts_with("R1.2 from net"), "{lost}");
}

#[test]
fn paper_open_save_and_delete_leave_nothing_odd() {
    let mut s = Session::new(samples::divider());
    let root = s.project().root;
    // The sample is drawn around the origin, outside a frame that starts there.
    let r = run(
        &mut s,
        "schematic.set_paper",
        json!({"sheet": root, "paper": "A4"}),
    );
    assert_eq!(r["moved"], true);
    let page = paper_size("A4").unwrap();
    let inside = |q: &Pt| q.x.0 > 0 && q.y.0 > 0 && q.x < page.x && q.y < page.y;
    assert!(
        s.project().sheets[&root]
            .wires
            .values()
            .flat_map(|w| &w.path)
            .all(inside)
    );
    let nets = cc_net::extract(s.project()).0;
    assert_eq!(nets, cc_net::extract(&samples::divider()).0);
    let again = run(
        &mut s,
        "schematic.set_paper",
        json!({"sheet": root, "paper": "A4"}),
    );
    assert_eq!(again["moved"], false);
    // A saved pour is fresh again after opening.
    run(&mut s, "pour.create", json!({"net": "0", "layer": 31}));
    let dir = std::env::temp_dir().join(format!("cc-engine-open-{}", std::process::id()));
    let path = dir.join("Lamp");
    run(&mut s, "project.new", json!({}));
    run(&mut s, "project.save", json!({"path": path}));
    assert_eq!(s.project().name, "Lamp");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(
        &mut s,
        "project.save",
        json!({"path": path, "overwrite": true}),
    );
    run(&mut s, "project.open", json!({"path": path}));
    std::fs::remove_dir_all(&dir).unwrap();
    let b = s.project().board.as_ref().unwrap();
    assert!(
        b.zones
            .values()
            .all(|z| z.filled_at.is_some() && !z.fill.is_empty())
    );
    // Junctions go with their last wire.
    let sheet = &s.project().sheets[&root];
    assert!(!sheet.junctions.is_empty());
    let mut all: Vec<Item> = sheet.wires.keys().map(|k| Item::Wire(root, *k)).collect();
    all.extend(sheet.symbols.keys().map(|k| Item::Symbol(root, *k)));
    run(&mut s, "edit.delete", json!({"items": all}));
    assert!(s.project().sheets[&root].junctions.is_empty());
}

#[test]
fn a_move_never_joins_nets_silently() {
    let g = |x: i64, y: i64| Pt::new(x * 1_270_000, y * 1_270_000);
    let mut s = Session::new(samples::divider());
    run(&mut s, "project.new", json!({}));
    run(
        &mut s,
        "schematic.place",
        json!({"part": "GND", "at": g(0, 2)}),
    );
    let c = run(
        &mut s,
        "schematic.place",
        json!({"part": "C", "at": g(-10, 2)}),
    )["id"]
        .clone();
    let nets = |s: &Session| {
        cc_net::extract(s.project())
            .0
            .iter()
            .filter(|n| n.pins.len() > 1)
            .count()
    };
    for path in [
        vec![g(0, 2), g(0, 4), g(-10, 4)],
        vec![g(0, 2), g(-5, 2), g(-5, 4), g(-10, 4)],
    ] {
        run(&mut s, "schematic.wire", json!({"path": path}));
    }
    let before = nets(&s);
    let pins = |s: &Session| {
        let all = cc_net::extract(s.project()).0;
        all.iter().map(|n| n.pins.len()).max()
    };
    let size = pins(&s);
    let r = run(&mut s, "schematic.move", json!({"id": c, "to": g(-22, 16)}));
    assert!(
        !r["joined"].is_null() || (nets(&s), pins(&s)) == (before, size),
        "{r}"
    );
    let mut s = Session::new(samples::divider());
    let sym = s.project().sheets[&s.project().root]
        .symbols
        .keys()
        .next()
        .copied()
        .unwrap();
    let id = json!(sym);
    run(
        &mut s,
        "schematic.set_field",
        json!({"id": id, "key": "Value", "value": "47k"}),
    );
    let p = s.project();
    assert_eq!(p.sheets[&p.root].symbols[&sym].fields["value"], "47k");
    assert!(!p.sheets[&p.root].symbols[&sym].fields.contains_key("Value"));
}
#[test]
fn wrong_nets_locks_and_layers_are_refused() {
    let mut s = Session::new(samples::divider());
    let fail = |s: &mut Session, id: &str, q: Value| s.execute(id, &q).unwrap_err().code;
    assert_eq!(
        fail(&mut s, "pour.create", json!({"net": "gone", "layer": 31})),
        "invalid_params"
    );
    let r = run(
        &mut s,
        "class.set",
        json!({"name": "a", "nets": ["OUTT"], "limits": {}}),
    );
    assert_eq!(r["unknown_nets"], json!(["OUTT"]));
    let r = run(
        &mut s,
        "rule.set",
        json!({"name": "b", "scope": {"Net": "0"}, "limits": {}}),
    );
    assert!(r["unknown_nets"].is_null());
    let track = run(
        &mut s,
        "route.track",
        json!({"net": "0", "layer": 0, "path": [Pt::mm(1.0, 1.0), Pt::mm(2.0, 1.0)]}),
    );
    let item = json!({"Track": track["ids"][0]});
    run(
        &mut s,
        "edit.lock",
        json!({"items": [item], "locked": true}),
    );
    assert_eq!(
        fail(&mut s, "edit.delete", json!({"items": [item]})),
        "locked"
    );
}
#[cfg(unix)]
#[test]
fn links_and_foreign_files_are_left_alone() {
    use std::os::unix::fs::symlink;
    let base = std::env::temp_dir().join(format!("cc-engine-links-{}", std::process::id()));
    let (inner, outer) = (base.join("in"), base.join("out"));
    std::fs::create_dir_all(inner.join("p")).unwrap();
    std::fs::create_dir_all(&outer).unwrap();
    let access = Access {
        roots: Some(vec![inner.clone()]),
        ..Default::default()
    };
    let mut s = Session::new(samples::divider());
    symlink(&outer, inner.join("p/sheets")).unwrap();
    let q = json!({"path": inner.join("p")});
    let e = s.execute_with("project.save", &q, &access).unwrap_err();
    assert_eq!(e.code, "outside_allowed");
    // A link that leads nowhere yet must not be written through.
    std::fs::create_dir(inner.join("g")).unwrap();
    symlink(outer.join("new.gbr"), inner.join("g/edge.gbr")).unwrap();
    let q = json!({"path": inner.join("g"), "overwrite": true});
    s.execute_with("export.gerber", &q, &access).unwrap();
    assert_eq!(std::fs::read_dir(&outer).unwrap().count(), 0);
    // A board file without a manifest belongs to someone else.
    let q = json!({"path": inner.join("other")});
    std::fs::create_dir(inner.join("other")).unwrap();
    std::fs::write(inner.join("other/board.json"), "mine").unwrap();
    assert_eq!(s.execute("project.save", &q).unwrap_err().code, "exists");
    assert_eq!(
        std::fs::read_to_string(inner.join("other/board.json")).unwrap(),
        "mine"
    );
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn the_autorouter_takes_an_area_and_improves_what_is_there() {
    let mut s = Session::new(samples::divider());
    let corner = |x: f64, y: f64| json!(Pt::mm(x, y));
    let far = json!([corner(900., 900.), corner(901., 900.), corner(901., 901.)]);
    let r = run(&mut s, "route.auto", json!({"area": far}));
    assert_eq!((&r["tracks"], &r["failed"]), (&json!(0), &json!([])));
    let e = s.execute("route.auto", &json!({"area": [corner(0., 0.)]}));
    assert_eq!(e.unwrap_err().field.as_deref(), Some("area"));
    run(&mut s, "route.auto", json!({"via_in_pad": true}));
    let r = run(&mut s, "route.auto", json!({"improve": true}));
    assert!(r["removed"]["tracks"].is_u64(), "{r}");
    let b = s.project().board.as_ref().unwrap();
    assert!(cc_net::ratsnest(b).is_empty());
}

#[test]
fn autorouting_leaves_the_zones_filled() {
    let mut s = Session::new(samples::divider());
    run(&mut s, "pour.create", json!({"net": "0", "layer": 31}));
    run(&mut s, "route.auto", json!({}));
    let b = s.project().board.as_ref().unwrap();
    assert!(
        b.zones
            .values()
            .all(|z| z.filled_at.is_some() && !z.fill.is_empty())
    );
    assert!(cc_net::ratsnest(b).is_empty());
    assert_eq!(run(&mut s, "drc.run", json!({}))["findings"], json!([]));
}

#[test]
fn names_are_one_line() {
    let mut s = Session::new(samples::divider());
    let root = s.project().root;
    let wire = *s.project().sheets[&root].wires.keys().next().unwrap();
    let q = json!({"path": [Pt::mm(50.8, 50.8), Pt::mm(63.5, 50.8)], "net_name": "A\nB"});
    assert_eq!(
        s.execute("schematic.wire", &q).unwrap_err().code,
        "invalid_params"
    );
    let q = json!({"sheet": root, "wire": wire, "name": "A\nB"});
    assert_eq!(
        s.execute("net.rename", &q).unwrap_err().code,
        "invalid_params"
    );
}

#[test]
fn copper_keeps_away_from_a_slot_milled_by_a_footprint() {
    let mut s = Session::new(samples::divider());
    run(&mut s, "pour.create", json!({"net": "0", "layer": 0}));
    run(&mut s, "route.auto", json!({}));
    let mut p = (**s.project()).clone();
    let b = p.board.as_mut().unwrap();
    let mut jack = b.footprints.values().next().unwrap().clone();
    (jack.at, jack.rot, jack.back) = (Pt::mm(30.0, 24.0), Angle(90_000), false);
    (jack.designator, jack.symbol) = ("X1".into(), None);
    jack.nets.clear();
    jack.footprint.pads.clear();
    let corners = [(-2.0, -1.0), (2.0, -1.0), (2.0, 1.0), (-2.0, 1.0)];
    let slot = corners.map(|c| Pt::mm(c.0, c.1));
    jack.footprint.drawings = vec![Drawing {
        layer: EDGE,
        width: Nm(100_000),
        kind: DrawingKind::Poly(Poly {
            outer: slot.to_vec(),
            holes: vec![],
        }),
    }];
    b.footprints.insert(FootprintId(77), jack);
    // Copper that was poured before the slot was there runs across it.
    let codes = |p: &Project| -> BTreeSet<String> {
        let all = cc_drc::Drc::new(p).check(&Cancel::default());
        all.into_iter().map(|f| f.code).collect()
    };
    assert!(codes(&p).contains("edge-clearance"), "{:?}", codes(&p));
    let mut s = Session::new(p);
    run(&mut s, "pour.fill", json!({}));
    assert_eq!(codes(s.project()), BTreeSet::new());
    let b = s.project().board.as_ref().unwrap();
    assert!(
        b.zones
            .values()
            .all(|z| z.fill.values().any(|f| !f.is_empty()))
    );
}
