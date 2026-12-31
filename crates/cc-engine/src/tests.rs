use super::*;
use cc_model::*;
use serde_json::json;

fn session() -> Session {
    let pin = |n: &str, x| Pin {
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
        ("pour.create", json!({"net":"0","layer":31})),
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
    for bad in ["out", "in/../out", "in/new/../../out", "in/link/x"] {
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
