//! The commands of `edit_ops`.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

const G: i64 = 1_270_000;
const MM: i64 = 1_000_000;
fn g(x: i64, y: i64) -> Value {
    pt(x * G, y * G)
}
fn root(s: &Session) -> &Sheet {
    &s.project().sheets[&s.project().root]
}
fn board_of(s: &Session) -> &Board {
    s.project().board.as_ref().unwrap()
}
fn sym(n: u128) -> Item {
    Item::Symbol(SheetId(1), SymbolId(n))
}
fn wire(n: u128) -> Item {
    Item::Wire(SheetId(1), WireId(n))
}
fn fp(n: u128) -> Item {
    Item::Footprint(FootprintId(n))
}
/// Every pin of the project, grouped by net, by designator.
fn connected(p: &Project) -> BTreeSet<BTreeSet<String>> {
    let symbols: BTreeMap<SymbolId, &Symbol> = p
        .sheets
        .values()
        .flat_map(|s| s.symbols.iter().map(|(k, y)| (*k, y)))
        .collect();
    let nets = cc_net::extract(p).0;
    let pin = |r: &PinRef| format!("{}.{}", symbols[&r.symbol].designator, r.pin);
    let nets = nets
        .iter()
        .map(|n| n.pins.iter().map(|(_, r)| pin(r)).collect());
    nets.collect()
}
fn designators(p: &Project) -> Vec<String> {
    let all = p.sheets.values().flat_map(|s| s.symbols.values());
    let mut out: Vec<String> = all.map(|y| y.designator.clone()).collect();
    out.sort();
    out
}

#[test]
fn any_group_moves_without_changing_a_net() {
    let old = samples::divider();
    let (mut moved, mut blocked) = (0, 0);
    for mask in (1u32..1 << 11).step_by(7) {
        let picked = (0..11).filter(|n| mask & (1 << n) != 0);
        let items: Vec<Item> = picked
            .map(|n| if n < 5 { sym(n + 1) } else { wire(n - 4) })
            .collect();
        for (x, y) in [(0, -3), (5, 0), (-2, 7), (1, 1)] {
            let mut s = Session::new(old.clone());
            match s.execute("edit.move", &json!({"items": items, "by": g(x, y)})) {
                Ok(_) => {
                    moved += 1;
                    assert_eq!(connected(&old), connected(s.project()), "{items:?} {x} {y}");
                    for item in &items {
                        if let Item::Symbol(_, id) = item {
                            let was = old.sheets[&old.root].symbols[id].at;
                            assert_eq!(root(&s).symbols[id].at, was + Pt::new(x * G, y * G));
                        }
                    }
                    let whole = |w: &Wire| w.path.windows(2).all(|w| w[0] != w[1]);
                    assert!(root(&s).wires.values().all(whole));
                }
                Err(e) => {
                    blocked += 1;
                    assert_eq!(e.code, "blocked", "{e:?}");
                    assert!(
                        e.message.contains("join"),
                        "{items:?} {x} {y}: {}",
                        e.message
                    );
                    assert_eq!(**s.project(), old);
                }
            }
        }
    }
    println!("{moved} moved, {blocked} blocked");
    assert!(blocked * 5 < moved, "{moved} moved, {blocked} blocked");
}
#[test]
fn inner_wires_move_rigidly_and_outer_wires_follow() {
    let mut s = Session::new(samples::divider());
    // D1 and R2 with the wires between them; wire 3 hangs on wire 2, wires 2 and 5 lead outside.
    let old = root(&s).clone();
    let by = Pt::new(6 * G, 0);
    run(
        &mut s,
        "edit.move",
        json!({"items": [sym(1), sym(5)], "by": pt(-6 * G, 0)}),
    );
    let w = |s: &Session, n| root(s).wires[&WireId(n)].path.clone();
    let left: Vec<Pt> = old.wires[&WireId(4)].path.iter().map(|q| *q - by).collect();
    assert_eq!(w(&s, 4), left, "V1 to GND is inside the selection");
    assert_eq!(w(&s, 1).last(), old.wires[&WireId(1)].path.last());
    assert_eq!(w(&s, 1)[0], old.wires[&WireId(1)].path[0] - by);
    assert_eq!(w(&s, 6), old.wires[&WireId(6)].path);
    // There and back is the same drawing.
    run(
        &mut s,
        "edit.move",
        json!({"items": [sym(1), sym(5)], "by": pt(6 * G, 0)}),
    );
    assert_eq!(root(&s).wires.len(), old.wires.len());
    assert_eq!(connected(&samples::divider()), connected(s.project()));
}
#[test]
fn a_wire_alone_keeps_its_ends() {
    let mut s = Session::new(samples::divider());
    for (n, by) in [(5, g(0, 2)), (2, g(0, -2)), (4, g(-2, 0))] {
        let old = root(&s).wires[&WireId(n)].path.clone();
        run(&mut s, "edit.move", json!({"items": [wire(n)], "by": by}));
        let new = &root(&s).wires[&WireId(n)].path;
        assert_eq!((old.first(), old.last()), (new.first(), new.last()), "{n}");
        assert_ne!(&old, new, "{n}");
        assert_eq!(connected(&samples::divider()), connected(s.project()));
    }
    assert_eq!(root(&s).wires.len(), 6);
}
#[test]
fn moving_never_joins_silently_and_gaps_get_a_wire() {
    let mut s = Session::new(samples::divider());
    // R2 to a place where its pin 1 meets V1's pin 2.
    let onto = json!({"items": [sym(4)], "by": g(-14, 4)});
    refuse(&mut s, "edit.move", onto, "blocked", None);
    let mut s = session();
    // Two parts touching pin to pin, no wire.
    let a = place(&mut s, 0, 0)["id"].clone();
    place(&mut s, 4 * G, 0);
    let before = connected(s.project());
    let sheet = s.project().root;
    let items = json!([{"Symbol": [sheet, a]}]);
    run(
        &mut s,
        "edit.move",
        json!({"items": items, "by": g(-3, -3)}),
    );
    assert_eq!(connected(s.project()), before);
    assert_eq!(root(&s).wires.len(), 1);
    // The new wire follows from now on.
    run(&mut s, "edit.move", json!({"items": items, "by": g(-3, 2)}));
    assert_eq!(connected(s.project()), before);
    assert_eq!(root(&s).wires.len(), 1);
}
#[test]
fn sheet_boxes_and_marks_move_along() {
    let mut s = Session::new(samples::divider());
    let sheet = s.project().root;
    let add = json!({"name": "Load", "at": g(20, 0), "size": g(4, 4)});
    let child = run(&mut s, "schematic.sheet_add", add)["id"].clone();
    let port = json!({"sheet": child, "name": "in", "at": g(20, 2)});
    run(&mut s, "schematic.sheet_port", port);
    let inner = json!({"path": [g(0, 0), g(2, 0)], "net_name": "in", "sheet": child});
    run(&mut s, "schematic.wire", inner);
    let outer = json!({"path": [g(14, -2), g(16, -2), g(16, 2), g(20, 2)]});
    let w = run(&mut s, "schematic.wire", outer)["id"].clone();
    run(
        &mut s,
        "schematic.place",
        json!({"part": "R", "at": g(0, 20)}),
    );
    run(&mut s, "schematic.no_connect", json!({"at": g(0, 18)}));
    let r3 = *root(&s).symbols.keys().next_back().unwrap();
    let items = json!([{"Sheet": [sheet, child]}, {"Symbol": [sheet, r3]}]);
    run(&mut s, "edit.move", json!({"items": items, "by": g(5, 1)}));
    let r = &root(&s).children[0];
    assert_eq!(
        (r.at, r.ports[0].1),
        (Pt::new(25 * G, G), Pt::new(25 * G, 3 * G))
    );
    let w: WireId = serde_json::from_value(w).unwrap();
    assert_eq!(root(&s).wires[&w].path.last(), Some(&r.ports[0].1));
    assert_eq!(root(&s).no_connects, [Pt::new(5 * G, 19 * G)]);
}
#[test]
fn board_items_move_and_locked_ones_are_named() {
    let mut s = Session::new(samples::divider());
    let track = |y: i64| json!({"layer": 0, "net": "in", "path": [pt(0, y), pt(MM, y)]});
    let a = run(&mut s, "route.track", track(MM))["ids"][0].clone();
    let b = run(&mut s, "route.track", track(2 * MM))["ids"][0].clone();
    let old = board_of(&s).clone();
    let by = json!({"items": [fp(1), {"Track": a}], "by": pt(MM, 5)});
    run(&mut s, "edit.move", by);
    let id = |v: &Value| -> TrackId { serde_json::from_value(v.clone()).unwrap() };
    let d = Pt::new(MM, 5);
    let new = board_of(&s);
    assert_eq!(
        new.footprints[&FootprintId(1)].at,
        old.footprints[&FootprintId(1)].at + d
    );
    assert_eq!(
        new.tracks[&id(&a)].seg,
        Seg::Line {
            a: Pt::new(0, MM) + d,
            b: Pt::new(MM, MM) + d
        }
    );
    assert_eq!(new.tracks[&id(&b)], old.tracks[&id(&b)]);
    let both = json!([fp(2), {"Track": b}]);
    run(&mut s, "edit.lock", json!({"items": both, "locked": true}));
    let e = s
        .execute(
            "edit.move",
            &json!({"items": [fp(1), fp(2), {"Track": b}], "by": pt(1, 0)}),
        )
        .unwrap_err();
    assert_eq!(e.code, "locked");
    assert!(
        e.message.contains("R1") && e.message.contains("net in"),
        "{}",
        e.message
    );
    assert!(!e.message.contains("V1"));
    let align = json!({"items": [fp(1), fp(2)], "how": "left"});
    refuse(&mut s, "edit.align", align, "locked", Some("items"));
    run(&mut s, "edit.lock", json!({"items": both, "locked": false}));
    run(&mut s, "edit.move", json!({"items": both, "by": pt(1, 0)}));
    let far = json!({"items": [fp(1)], "by": pt(1_000_000_000, 0)});
    refuse(&mut s, "edit.move", far, BAD, Some("by"));
    let no = json!({"items": [sym(1)], "locked": true});
    refuse(&mut s, "edit.lock", no, BAD, Some("items"));
}
#[test]
fn bad_selections_are_refused() {
    let mut s = Session::new(samples::divider());
    let calls = [
        ("edit.move", "by", pt(1, 1)),
        ("edit.duplicate", "by", pt(1, 1)),
        ("edit.align", "how", json!("left")),
        ("edit.lock", "locked", json!(true)),
    ];
    for (id, key, v) in calls {
        for (items, code) in [
            (json!([]), BAD),
            (json!([{"Net": "in"}]), BAD),
            (json!([{"Pad": [FootprintId(1), "1"]}]), BAD),
            (json!([{"Symbol": [NONE, NONE]}]), "not_found"),
            (json!([{"Wire": [SheetId(1), NONE]}]), "not_found"),
            (json!([{"Zone": NONE}]), "not_found"),
        ] {
            let p = json!({"items": items, key: v});
            refuse(&mut s, id, p, code, Some("items"));
        }
    }
}

/// The sample with a child sheet, a routed track, a via and a zone.
fn rich() -> Session {
    let mut s = Session::new(samples::divider());
    let add = json!({"name": "Load", "at": g(20, 0), "size": g(4, 4)});
    let child = run(&mut s, "schematic.sheet_add", add)["id"].clone();
    let port = json!({"sheet": child, "name": "in", "at": g(20, 2)});
    run(&mut s, "schematic.sheet_port", port);
    let r = json!({"part": "R", "at": g(0, 2), "sheet": child});
    run(&mut s, "schematic.place", r);
    let inner = json!({"path": [g(0, 0), g(2, 0)], "net_name": "in", "sheet": child});
    run(&mut s, "schematic.wire", inner);
    let track = json!({"layer": 0, "net": "in", "path": [pt(0, 0), pt(MM, 0)]});
    run(&mut s, "route.track", track);
    let via = json!({"net": "out", "at": pt(3 * MM, 3 * MM)});
    run(&mut s, "route.via", via);
    run(&mut s, "pour.create", json!({"net": "0", "layer": 31}));
    let text =
        json!({"kind": {"Text": {"at": g(0, -8), "text": "Divider", "height": G, "rot": 0}}});
    run(&mut s, "schematic.shape", text);
    s
}
fn everything(s: &Session) -> Vec<Item> {
    let (k, r, b) = (s.project().root, root(s), board_of(s));
    let mut out: Vec<Item> = Vec::new();
    out.extend(r.symbols.keys().map(|x| Item::Symbol(k, *x)));
    out.extend(r.wires.keys().map(|x| Item::Wire(k, *x)));
    out.extend(r.shapes.keys().map(|x| Item::Shape(k, *x)));
    out.extend(r.children.iter().map(|x| Item::Sheet(k, x.sheet)));
    out.extend(b.footprints.keys().map(|x| Item::Footprint(*x)));
    out.extend(b.tracks.keys().map(|x| Item::Track(*x)));
    out.extend(b.vias.keys().map(|x| Item::Via(*x)));
    out.extend(b.zones.keys().map(|x| Item::Zone(*x)));
    out.extend(b.drawings.keys().map(|x| Item::BoardShape(*x)));
    out
}
#[test]
fn a_clip_carries_everything_to_another_project() {
    let mut a = rich();
    let items = everything(&a);
    let clip = run(&mut a, "edit.copy", json!({"items": items}))["clip"].clone();
    // Through text, as the system clipboard does it.
    let clip: Value = serde_json::from_str(&clip.to_string()).unwrap();
    assert!(!a.project().sheets.is_empty() && clip["parts"].as_object().unwrap().len() == 4);

    let mut b = Session::new(Project::default());
    run(&mut b, "project.new", json!({}));
    let out = run(&mut b, "edit.paste", json!({"clip": clip, "at": g(3, 3)}));
    assert_eq!(out["items"].as_array().unwrap().len(), items.len());
    // Nothing was in the way, so the names stay; the circuit is the same.
    assert_eq!(connected(a.project()), connected(b.project()));
    assert_eq!(b.project().sheets.len(), 2);
    assert_eq!(b.project().parts.len(), 4);
    let (x, y) = (board_of(&a), board_of(&b));
    let nets = |b: &Board| {
        let t = b.tracks.values().map(|t| t.net.clone());
        t.chain(b.vias.values().map(|v| v.net.clone()))
            .chain(b.zones.values().map(|z| z.net.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(nets(x), nets(y));
    for f in y.footprints.values() {
        let linked = &root(&b).symbols[&f.symbol.unwrap()];
        assert_eq!(linked.designator, f.designator);
    }
    let on_grid = |q: &Pt| q.x.0 % G == 0 && q.y.0 % G == 0;
    assert!(root(&b).symbols.values().all(|y| on_grid(&y.at)));
    assert_eq!(root(&b).junctions.len(), 2);
    let e = run(&mut b, "board.update_from_schematic", json!({}));
    assert!(
        !e["changes"].to_string().contains("removed"),
        "the pasted footprints belong to the pasted symbols: {e}"
    );

    // Again: every name is taken now, parts are shared, the child sheet gets its own name.
    let before = connected(b.project());
    run(&mut b, "edit.paste", json!({"clip": clip, "at": g(3, 40)}));
    let names = designators(b.project());
    let unique: BTreeSet<&String> = names.iter().collect();
    assert_eq!(unique.len(), names.len(), "{names:?}");
    assert_eq!(names.len(), 2 * designators(a.project()).len());
    assert_eq!((b.project().parts.len(), b.project().sheets.len()), (4, 3));
    let titles: BTreeSet<&str> = b
        .project()
        .sheets
        .values()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(titles.len(), 3);
    assert_ne!(before, connected(b.project()));
    run(&mut b, "edit.undo", json!({}));
    assert_eq!(before, connected(b.project()));
}
#[test]
fn board_copper_keeps_only_nets_that_exist() {
    let mut a = rich();
    let copper: Vec<Item> = everything(&a)
        .into_iter()
        .filter(|i| matches!(i, Item::Track(_) | Item::Via(_) | Item::Footprint(_)))
        .collect();
    let clip = run(&mut a, "edit.copy", json!({"items": copper}))["clip"].clone();
    let paste = json!({"clip": clip, "at": pt(0, 0)});
    let mut b = Session::new(Project::default());
    run(&mut b, "edit.paste", paste.clone());
    let new = board_of(&b);
    assert!(new.tracks.values().all(|t| t.net.is_none()));
    assert!(new.vias.values().all(|v| v.net.is_none()));
    assert!(
        new.footprints
            .values()
            .all(|f| f.nets.is_empty() && f.symbol.is_none())
    );
    // Here the nets exist, but the symbols already have their footprints.
    run(&mut a, "edit.paste", paste);
    let new = board_of(&a);
    assert!(
        new.tracks
            .values()
            .all(|t| t.net == Some(NetName("in".into())))
    );
    let names: BTreeSet<&str> = new
        .footprints
        .values()
        .map(|f| f.designator.as_str())
        .collect();
    assert_eq!((new.footprints.len(), names.len()), (8, 8));
    assert_eq!(
        new.footprints
            .values()
            .filter(|f| f.symbol.is_some())
            .count(),
        4
    );
    // An inner layer the board does not have.
    let mut inner = clip.clone();
    let track = inner["board"]["tracks"].as_object_mut().unwrap();
    track.values_mut().next().unwrap()["layer"] = json!(1);
    let p = json!({"clip": inner, "at": pt(0, 0)});
    refuse(&mut a, "edit.paste", p, BAD, Some("clip"));
}
#[test]
fn duplicate_is_exact_and_renumbers() {
    let mut s = Session::new(samples::divider());
    let out = run(
        &mut s,
        "edit.duplicate",
        json!({"items": [sym(2), sym(4), sym(5)], "by": g(0, 30)}),
    );
    let new: Vec<Item> = serde_json::from_value(out["items"].clone()).unwrap();
    assert_eq!(new.len(), 3);
    assert_eq!(
        designators(s.project()),
        ["#PWR1", "#PWR2", "D1", "R1", "R2", "R3", "R4", "V1"]
    );
    let r3 = root(&s)
        .symbols
        .values()
        .find(|y| y.designator == "R3")
        .unwrap();
    assert_eq!((r3.at, r3.rot), (Pt::new(4 * G, 26 * G), Angle(90_000)));
    assert_eq!(s.undo_depth(), 1);
}
#[test]
fn a_different_part_with_the_same_name_gets_its_own_name() {
    let mut a = Session::new(samples::divider());
    let clip = run(&mut a, "edit.copy", json!({"items": [sym(4)]}))["clip"].clone();
    let mut b = Session::new(samples::divider());
    let mut part = b.project().parts[&samples::part_id("R")].clone();
    part.fields.insert("tolerance".into(), "1%".into());
    let save = json!({"id": samples::part_id("R"), "part": part});
    run(&mut b, "library.part_save", save);
    run(&mut b, "edit.paste", json!({"clip": clip, "at": g(0, 40)}));
    let names: Vec<&str> = b
        .project()
        .parts
        .values()
        .map(|x| x.name.as_str())
        .collect();
    assert!(names.contains(&"R") && names.contains(&"R_2"), "{names:?}");
}
#[test]
fn hostile_clips_are_refused() {
    let mut a = rich();
    let items = everything(&a);
    let good = run(&mut a, "edit.copy", json!({"items": items}))["clip"].clone();
    let child = good["sheets"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    let first = |v: &Value| v.as_object().unwrap().keys().next().unwrap().clone();
    let symbol = first(&good["sheet"]["symbols"]);
    let wire = first(&good["sheet"]["wires"]);
    let part = first(&good["parts"]);
    let via = first(&good["board"]["vias"]);
    let track = first(&good["board"]["tracks"]);
    let foot = first(&good["board"]["footprints"]);
    let zone = first(&good["board"]["zones"]);
    let own_child = good["sheet"]["children"][0].clone();
    for (path, v) in [
        ("/format".into(), json!(io::FORMAT + 1)),
        ("/sheets".into(), json!({})),
        ("/parts".into(), json!({})),
        ("/board".into(), json!(null)),
        ("/board/tracks".into(), json!([1])),
        (format!("/sheet/symbols/{symbol}/part"), json!(NONE)),
        (format!("/sheet/symbols/{symbol}/at"), json!("here")),
        (format!("/sheet/wires/{wire}/path"), json!([])),
        ("/sheet/children/0/size".into(), pt(0, 1)),
        ("/sheet/children".into(), json!([own_child, own_child])),
        (format!("/sheets/{child}/children"), json!([own_child])),
        (format!("/sheets/{child}/name"), json!("a/b")),
        (format!("/sheets/{child}/name"), json!("")),
        (format!("/parts/{part}/name"), json!("a\u{0}b")),
        (format!("/board/tracks/{track}/width"), json!(0)),
        (format!("/board/vias/{via}/drill"), json!(-5)),
        (format!("/board/vias/{via}/to"), json!(3)),
        (format!("/board/zones/{zone}/outline"), json!([pt(0, 0)])),
        (
            format!("/board/footprints/{foot}/footprint/pads/0/size"),
            pt(-1, 1),
        ),
    ] {
        let mut clip = good.clone();
        *clip.pointer_mut(&path).unwrap_or_else(|| panic!("{path}")) = v;
        let p = json!({"clip": clip, "at": pt(0, 0)});
        refuse(&mut a, "edit.paste", p, BAD, Some("clip"));
    }
    for clip in [json!({}), json!(5), json!("x"), json!([])] {
        let p = json!({"clip": clip, "at": pt(0, 0)});
        refuse(&mut a, "edit.paste", p, BAD, Some("clip"));
    }
    let mut far = good.clone();
    far["sheet"]["symbols"][&symbol]["at"] = pt(2_000_000_000, 0);
    let p = json!({"clip": far, "at": pt(0, 0)});
    refuse(&mut a, "edit.paste", p, BAD, None);
    let edge = json!({"clip": good, "at": pt(1_000_000_000, 0)});
    refuse(&mut a, "edit.paste", edge, BAD, Some("by"));
    let mut big = good.clone();
    big["sheet"]["name"] = json!("x".repeat(17 << 20));
    let p = json!({"clip": big, "at": pt(0, 0)});
    let e = a.execute("edit.paste", &p).unwrap_err();
    assert!(e.message.contains("16 MiB"));
    // A sheet that nothing refers to is not pasted; a lost wire hint is dropped.
    let mut odd = good.clone();
    odd["sheets"][NONE] = odd["sheets"][&child].clone();
    odd["sheet"]["wires"][&wire]["from"] = json!({"symbol": NONE, "pin": "1"});
    let sheets = a.project().sheets.len();
    run(&mut a, "edit.paste", json!({"clip": odd, "at": g(0, 60)}));
    assert_eq!(a.project().sheets.len(), sheets + 1);
}

#[test]
fn align_and_distribute_use_boxes_and_keep_wires() {
    let mut s = Session::new(samples::divider());
    let old = connected(s.project());
    run(
        &mut s,
        "edit.align",
        json!({"items": [sym(3), sym(4), wire(2)], "how": "top"}),
    );
    assert_eq!(connected(s.project()), old);
    // The footprints: the resistors' left edges meet.
    run(
        &mut s,
        "edit.align",
        json!({"items": [fp(2), fp(4)], "how": "left"}),
    );
    let at = |s: &Session, n| board_of(s).footprints[&FootprintId(n)].at;
    assert_eq!(at(&s, 2).x, at(&s, 4).x);
    assert_eq!(at(&s, 4).y, Nm::mm(15.0));
    // Three equal resistors in a row with uneven gaps.
    let mut s = session();
    let ids: Vec<Value> = [0, 10, 40]
        .map(|x| place(&mut s, x * G, x * G)["id"].clone())
        .to_vec();
    let k = s.project().root;
    let items: Vec<Value> = ids.iter().map(|id| json!({"Symbol": [k, id]})).collect();
    let xs = |s: &Session| -> Vec<(i64, i64)> {
        let y = root(s).symbols.values();
        y.map(|y| (y.at.x.0 / G, y.at.y.0 / G)).collect()
    };
    let go = |s: &mut Session, how: &str| {
        run(s, "edit.align", json!({"items": items, "how": how}));
    };
    go(&mut s, "distribute_x");
    assert_eq!(xs(&s), [(0, 0), (20, 10), (40, 40)]);
    go(&mut s, "distribute_y");
    assert_eq!(xs(&s), [(0, 0), (20, 20), (40, 40)]);
    go(&mut s, "center_y");
    assert_eq!(xs(&s), [(0, 20), (20, 20), (40, 20)]);
    let two = json!({"items": items[..2], "how": "distribute_x"});
    refuse(&mut s, "edit.align", two, BAD, Some("items"));
    // In a row they cannot also share a column: they would sit on each other.
    let e = s
        .execute("edit.align", &json!({"items": items, "how": "left"}))
        .unwrap_err();
    assert_eq!(e.code, "blocked");
}

#[test]
fn annotate_fills_gaps_or_renumbers_by_position() {
    let mut s = session();
    for (x, y) in [(20, 0), (0, 0), (0, 10), (20, 10), (40, 0)] {
        place(&mut s, x * G, y * G);
    }
    let ids: Vec<SymbolId> = root(&s).symbols.keys().copied().collect();
    let mut p = (**s.project()).clone();
    let k = p.root;
    for (id, d) in ids.iter().zip(["R2", "R?", "R2", "", "J_USB"]) {
        let y = p.sheets.get_mut(&k).unwrap().symbols.get_mut(id).unwrap();
        y.designator = d.into();
    }
    let sweep = Analysis::DcSweep {
        source: "r1".into(),
        from: 0.0,
        to: 1.0,
        step: 1.0,
    };
    p.analyses.insert(AnalysisId(1), sweep);
    let mut s = Session::new(p);
    let now = |s: &Session| -> Vec<String> {
        let y = root(s).symbols.values();
        y.map(|y| y.designator.clone()).collect()
    };
    let out = run(&mut s, "schematic.annotate", json!({"scope": "missing"}));
    // Down the first column, then the second one; the older R2 keeps its number.
    assert_eq!(now(&s), ["R2", "R1", "R3", "R4", "J_USB"]);
    assert_eq!(
        out["changes"],
        json!([["R?", "R1"], ["R2", "R3"], ["", "R4"]])
    );
    let rev = s.revision();
    let out = run(&mut s, "schematic.annotate", json!({"scope": "missing"}));
    assert_eq!((out["changes"].clone(), s.revision()), (json!([]), rev));

    let all = json!({"scope": "all", "order": "across"});
    run(&mut s, "schematic.annotate", all.clone());
    assert_eq!(now(&s), ["R2", "R1", "R3", "R4", "J_USB"]);
    run(&mut s, "schematic.annotate", json!({"scope": "all"}));
    assert_eq!(now(&s), ["R3", "R1", "R2", "R4", "J_USB"]);
    let out = run(&mut s, "schematic.annotate", json!({"scope": "all"}));
    assert_eq!(out["changes"], json!([]), "the second run changes nothing");
    // R1 stayed R1 all the time, and so did the sweep's source; now it moves on.
    let far = json!({"id": ids[1], "to": g(60, 0)});
    run(&mut s, "schematic.move", far);
    run(&mut s, "schematic.annotate", json!({"scope": "all"}));
    assert_eq!(now(&s), ["R2", "R4", "R1", "R3", "J_USB"]);
    let Analysis::DcSweep { source, .. } = &s.project().analyses[&AnalysisId(1)] else {
        panic!()
    };
    assert_eq!(source, "R4");
}

#[test]
fn fields_text_paper_and_title_block() {
    let mut s = Session::new(samples::divider());
    let (r1, r2) = (SymbolId(2), SymbolId(4));
    let set = |ids: &[SymbolId], f: Value| json!({"ids": ids, "fields": f});
    let both = set(&[r1, r2], json!({"mpn": "RC-0402", "value": ""}));
    run(&mut s, "schematic.set_fields", both);
    let y = &root(&s).symbols[&r2];
    assert_eq!(y.fields, BTreeMap::from([("mpn".into(), "RC-0402".into())]));
    let name = |ids: &[SymbolId], d: &str| set(ids, json!({"designator": d}));
    run(&mut s, "schematic.set_fields", name(&[r1], "R7"));
    run(&mut s, "schematic.set_fields", name(&[r1], "R7"));
    for (ids, d) in [(vec![r1], "R2"), (vec![r1], ""), (vec![r1, r2], "R9")] {
        let p = name(&ids, d);
        refuse(&mut s, "schematic.set_fields", p, BAD, Some("fields"));
    }
    let blank = set(&[r1], json!({" ": "x"}));
    refuse(&mut s, "schematic.set_fields", blank, BAD, Some("fields"));
    let none = set(&[], json!({"a": "x"}));
    refuse(&mut s, "schematic.set_fields", none, BAD, Some("ids"));
    let lost = set(&[r1, SymbolId(99)], json!({"a": "x"}));
    refuse(&mut s, "schematic.set_fields", lost, "not_found", None);

    let swap = |f: &str, w: &str, k: Option<&str>| {
        let mut p = json!({"find": f, "with": w});
        if let Some(k) = k {
            p["key"] = json!(k);
        }
        p
    };
    let n = run(
        &mut s,
        "schematic.replace",
        swap("0402", "0603", Some("mpn")),
    );
    assert_eq!(n["count"], 2);
    let n = run(
        &mut s,
        "schematic.replace",
        swap("0603", "x", Some("value")),
    );
    assert_eq!(n["count"], 0);
    let n = run(&mut s, "schematic.replace", swap("out", "sense", None));
    assert_eq!(n["count"], 1);
    let nets = run(&mut s, "net.list", json!({}));
    assert_eq!(net_of(&nets, "R7.2")["name"], "sense");
    for (f, w, code, field) in [
        ("sense", "in", "blocked", None),
        ("sense", "0", "blocked", None),
        ("sense", "a/b", BAD, Some("with")),
        ("sense", "", BAD, Some("with")),
        ("", "a", BAD, Some("find")),
    ] {
        refuse(&mut s, "schematic.replace", swap(f, w, None), code, field);
    }

    let k = s.project().root;
    for paper in ["A3", "", "ansi_b"] {
        run(
            &mut s,
            "schematic.set_paper",
            json!({"sheet": k, "paper": paper}),
        );
        assert_eq!(root(&s).paper, paper);
    }
    let odd = json!({"sheet": k, "paper": "A9"});
    refuse(&mut s, "schematic.set_paper", odd, BAD, Some("paper"));
    let info = json!({"fields": {"company": "Ayaz", "revision": "B", "date": ""}});
    run(&mut s, "project.set_info", info);
    assert_eq!(s.project().info.len(), 2);

    let line = |x| json!({"Seg": {"Line": {"a": g(0, 0), "b": g(x, 0)}}});
    let id = run(
        &mut s,
        "schematic.shape",
        json!({"kind": line(3), "width": 9}),
    )["id"]
        .clone();
    let same = run(
        &mut s,
        "schematic.shape",
        json!({"id": id, "kind": line(4)}),
    );
    assert_eq!((same["id"].clone(), root(&s).shapes.len()), (id.clone(), 1));
    assert_eq!(root(&s).shapes.values().next().unwrap().width, Nm(9));
    for kind in [
        line(0),
        json!({"Circle": {"c": g(0, 0), "r": 0}}),
        json!({"Poly": {"outer": [g(0, 0)], "holes": []}}),
        json!({"Text": {"at": g(0, 0), "text": " ", "height": 5, "rot": 0}}),
        json!({"Text": {"at": g(0, 0), "text": "a", "height": 0, "rot": 0}}),
    ] {
        let p = json!({"kind": kind});
        refuse(&mut s, "schematic.shape", p, BAD, Some("kind"));
    }
    let lost = json!({"id": NONE, "kind": line(1)});
    refuse(&mut s, "schematic.shape", lost, "not_found", None);

    // All of it is in the saved project.
    let dir = std::env::temp_dir().join(format!("cc-engine-{}", String::from(SheetId::new())));
    run(&mut s, "project.save", json!({"path": dir}));
    assert_eq!(io::load(&dir).unwrap(), **s.project());
    std::fs::remove_dir_all(dir).unwrap();

    let gone = json!({"items": [{"Shape": [k, id]}]});
    run(&mut s, "edit.delete", gone.clone());
    assert!(root(&s).shapes.is_empty());
    refuse(&mut s, "edit.delete", gone, "not_found", Some("items"));
    let mut p = (**s.project()).clone();
    let text = DrawingKind::Circle {
        c: Pt::default(),
        r: Nm(5),
    };
    let d = Drawing {
        layer: F_SILK,
        width: Nm(1),
        kind: text,
    };
    p.board.as_mut().unwrap().drawings.insert(ShapeId(7), d);
    let mut s = Session::new(p);
    let items = json!({"items": [{"BoardShape": ShapeId(7)}]});
    run(&mut s, "edit.delete", items);
    assert!(board_of(&s).drawings.is_empty());
}
#[test]
fn replacing_a_label_takes_its_sheet_port_along() {
    let mut s = rich();
    let old = connected(s.project());
    let p = json!({"find": "in", "with": "feed", "key": "net_name"});
    assert_eq!(run(&mut s, "schematic.replace", p)["count"], 3);
    assert_eq!(root(&s).children[0].ports[0].0, "feed");
    assert_eq!(old, connected(s.project()));
}

/// xorshift: the same sequence on every run.
struct Dice(u64);
impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
    fn pick<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.below(all.len())]
    }
    fn step(&mut self) -> Value {
        g(self.below(21) as i64 - 10, self.below(21) as i64 - 10)
    }
}
/// Parameters for a random call; ids are of things that exist, so most calls succeed.
fn random_call(d: &mut Dice, s: &Session, clip: &Value) -> (&'static str, Value) {
    let mut items = everything(s);
    let n = 1 + d.below(6);
    let flag = d.below(2) == 0;
    let some: Vec<Item> = (0..n.min(items.len()))
        .map(|_| items.swap_remove(d.below(items.len())))
        .collect();
    let board: Vec<&Item> = some
        .iter()
        .filter(|i| matches!(i, Item::Footprint(_) | Item::Track(_) | Item::Via(_)))
        .collect();
    let aligned: Vec<Item> = everything(s)
        .into_iter()
        .filter(|i| {
            matches!(i, Item::Footprint(_)) == flag && matches!(i, Item::Symbol(..)) != flag
        })
        .collect();
    let ids: Vec<SymbolId> = root(s).symbols.keys().copied().collect();
    let feet: Vec<FootprintId> = board_of(s).footprints.keys().copied().collect();
    let (sheet, by) = (s.project().root, d.step());
    let calls = [
        ("edit.move", json!({"items": some, "by": by})),
        ("edit.duplicate", json!({"items": some, "by": by})),
        ("edit.paste", json!({"clip": clip, "at": by})),
        ("edit.delete", json!({"items": some})),
        ("edit.lock", json!({"items": board, "locked": flag})),
        (
            "edit.align",
            json!({"items": aligned, "how": *d.pick(&["left", "center_y", "distribute_x", "bottom"])}),
        ),
        (
            "edit.tidy",
            json!({"items": ids.iter().map(|k| Item::Symbol(sheet, *k)).collect::<Vec<_>>()}),
        ),
        (
            "schematic.annotate",
            json!({"scope": if flag { "all" } else { "missing" }, "order": "across"}),
        ),
        (
            "schematic.replace",
            json!({"find": *d.pick(&["in", "out", "3"]), "with": *d.pick(&["a", "in", "k"])}),
        ),
        (
            "schematic.shape",
            json!({"kind": {"Circle": {"c": by, "r": 1 + d.below(1000)}}}),
        ),
        (
            "schematic.set_paper",
            json!({"sheet": sheet, "paper": *d.pick(&["A4", "A0", ""])}),
        ),
        (
            "project.set_info",
            json!({"fields": {"revision": d.below(9).to_string()}}),
        ),
        (
            "schematic.place",
            json!({"part": *d.pick(&["R", "GND", "LED"]), "at": by}),
        ),
        ("schematic.wire", json!({"path": [by, d.step()]})),
        ("schematic.junction", json!({"at": by})),
        ("schematic.no_connect", json!({"at": by})),
        ("route.via", json!({"at": by, "net": "in"})),
        ("board.update_from_schematic", json!({})),
        ("pour.fill", json!({})),
    ];
    let (id, p) = d.pick(&calls).clone();
    match id {
        "schematic.replace" if ids.is_empty() => ("project.sample", json!({})),
        _ if d.below(8) == 0 && !ids.is_empty() => {
            let id = d.pick(&ids);
            match d.below(4) {
                0 => ("schematic.move", json!({"id": id, "to": by})),
                1 => ("schematic.rotate", json!({"id": id})),
                2 => ("schematic.mirror", json!({"id": id})),
                _ => (
                    "schematic.set_fields",
                    json!({"ids": [id], "fields": {"value": d.below(9).to_string()}}),
                ),
            }
        }
        _ if d.below(12) == 0 && !feet.is_empty() => {
            let id = d.pick(&feet);
            ("board.flip", json!({"id": id}))
        }
        _ => (id, p),
    }
}
#[test]
fn undoing_a_random_session_gives_the_original_back() {
    let mut done: BTreeMap<&str, usize> = BTreeMap::new();
    for seed in 1..=40 {
        let mut d = Dice(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
        let mut s = rich();
        let some = json!({"items": everything(&s)[..8]});
        let clip = run(&mut s, "edit.copy", some)["clip"].clone();
        let start = Session::new((**s.project()).clone());
        let mut s = start.clone();
        for _ in 0..25 {
            let (id, p) = random_call(&mut d, &s, &clip);
            let (before, depth) = (s.project().clone(), s.undo_depth());
            let ok = s.execute(id, &p).is_ok();
            let same = before == *s.project();
            assert_eq!(s.undo_depth(), depth + usize::from(!same), "{id} {p}");
            assert!(ok || same, "{id} failed and changed the project: {p}");
            if ok {
                *done.entry(id).or_default() += 1;
            }
            if ok && id == "edit.move" {
                assert_eq!(connected(&before), connected(s.project()), "{p}");
            }
            if !same && !matches!(id, "schematic.set_fields") {
                let names = designators(s.project());
                let unique: BTreeSet<&String> = names.iter().collect();
                assert_eq!(unique.len(), names.len(), "{id}: {names:?}");
            }
        }
        let end = s.project().clone();
        let steps = s.undo_depth();
        while s.can_undo() {
            run(&mut s, "edit.undo", json!({}));
        }
        assert_eq!(s.project(), start.project(), "seed {seed}");
        for _ in 0..steps {
            run(&mut s, "edit.redo", json!({}));
        }
        assert_eq!(s.project(), &end, "seed {seed}");
    }
    println!("{done:?}");
    for c in super::super::edit_ops::COMMANDS {
        let used = done.get(c.id).copied().unwrap_or_default();
        assert!(
            used > 5 || c.effect == Effect::Read,
            "{} ran {used} times",
            c.id
        );
    }
}

#[test]
fn a_pour_follows_the_board_edge() {
    let corners = [(0, 0), (20, 0), (20, 10), (10, 10), (10, 20), (0, 20)];
    let at = |i: usize| Pt::mm(corners[i % 6].0 as f64, corners[i % 6].1 as f64);
    let line = |i| Drawing {
        layer: EDGE,
        width: Nm(1),
        kind: DrawingKind::Seg(Seg::Line {
            a: at(i),
            b: at(i + 1),
        }),
    };
    let pour = |outline: Vec<Drawing>| {
        let mut p = samples::divider();
        p.board.as_mut().unwrap().outline = outline;
        let mut s = Session::new(p);
        run(&mut s, "pour.create", json!({"net": "0", "layer": 31}));
        board_of(&s).zones.values().next().unwrap().outline.clone()
    };
    let notch = Pt::mm(15.0, 15.0);
    // The order of the lines does not matter.
    let ring = pour([3, 0, 5, 1, 4, 2].map(line).to_vec());
    assert_eq!(ring.len(), 6);
    assert!(!cc_geom::in_ring(notch, &ring));
    // An open edge gives its bounding box.
    assert_eq!(pour([0, 1, 2, 4].map(line).to_vec()).len(), 4);
    let c = DrawingKind::Circle {
        c: Pt::mm(10.0, 10.0),
        r: Nm::mm(10.0),
    };
    let ring = pour(vec![Drawing { kind: c, ..line(0) }]);
    assert!(!cc_geom::in_ring(Pt::mm(1.0, 1.0), &ring) && cc_geom::in_ring(notch, &ring));
}

/// The sample with a filled pour, a copper circle and a teardrop.
fn with_drawing() -> Session {
    let mut p = samples::divider();
    let circle = |x: f64| Drawing {
        layer: B_CU,
        width: Nm(1),
        kind: DrawingKind::Circle {
            c: Pt::mm(x, 5.0),
            r: Nm::mm(1.0),
        },
    };
    let b = p.board.as_mut().unwrap();
    b.drawings.insert(ShapeId(7), circle(5.0));
    b.drawings.insert(ShapeId(8), circle(9.0));
    let drop = Zone {
        net: Some(NetName("in".into())),
        layers: vec![F_CU],
        outline: vec![Pt::mm(1.0, 1.0), Pt::mm(2.0, 1.0), Pt::mm(1.0, 2.0)],
        priority: cc_drc::TEARDROP,
        keepout: false,
        fill: Default::default(),
        filled_at: None,
    };
    b.zones.insert(ZoneId(9), drop);
    let mut s = Session::new(p);
    run(&mut s, "pour.create", json!({"net": "0", "layer": 31}));
    run(&mut s, "pour.fill", json!({}));
    s
}
#[test]
fn board_drawings_expire_fills_and_take_every_edit() {
    let shape = |n| Item::BoardShape(ShapeId(n));
    let fresh = |s: &Session| board_of(s).zones.values().all(|z| z.filled_at.is_some());
    let s = with_drawing();
    assert!(fresh(&s));
    let center = |s: &Session, n| match board_of(s).drawings[&ShapeId(n)].kind {
        DrawingKind::Circle { c, .. } => c,
        _ => panic!(),
    };
    let mut t = s.clone();
    let p = json!({"items": [shape(7)], "by": pt(MM, 0)});
    run(&mut t, "edit.move", p.clone());
    assert_eq!(center(&t, 7), Pt::mm(6.0, 5.0));
    assert!(!fresh(&t), "moved");
    let mut t = s.clone();
    run(&mut t, "edit.delete", json!({"items": [shape(7)]}));
    assert!(!fresh(&t) && board_of(&t).drawings.len() == 1, "deleted");
    let mut t = s.clone();
    run(&mut t, "edit.duplicate", p);
    assert!(!fresh(&t) && board_of(&t).drawings.len() == 3, "duplicated");
    let mut t = s.clone();
    let both = json!({"items": [shape(7), shape(8)], "how": "right"});
    run(&mut t, "edit.align", both);
    assert_eq!(center(&t, 7), center(&t, 8));
}
#[test]
fn teardrops_are_not_copied() {
    let mut s = with_drawing();
    let only = json!({"items": [Item::Zone(ZoneId(9))]});
    refuse(&mut s, "edit.copy", only, BAD, Some("items"));
    let zones = board_of(&s).zones.len();
    let items = everything(&s);
    let mut clip = run(&mut s, "edit.copy", json!({"items": items}))["clip"].clone();
    assert_eq!(clip["board"]["zones"].as_object().unwrap().len(), zones - 1);
    // Nor pasted, if one is in the clip anyway.
    clip["board"]["zones"][NONE] = json!(board_of(&s).zones[&ZoneId(9)]);
    run(&mut s, "edit.paste", json!({"clip": clip, "at": g(0, 40)}));
    let drops = board_of(&s).zones.values();
    assert_eq!(drops.filter(|z| z.priority >= cc_drc::TEARDROP).count(), 1);
    assert_eq!(board_of(&s).zones.len(), 2 * zones - 1);
}
