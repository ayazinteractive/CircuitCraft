use super::*;
use crate::Session;

fn board_of(s: &Session) -> &Board {
    s.project().board.as_ref().unwrap()
}
fn open(b: &Board) -> usize {
    cc_net::ratsnest(b).len()
}
fn part(b: &Board, name: &str) -> FootprintId {
    let hit = b.footprints.iter().find(|f| f.1.designator == name);
    *hit.unwrap_or_else(|| panic!("no {name}")).0
}
/// Tracks at an angle that is not a multiple of 45 degrees.
fn askew(b: &Board) -> usize {
    let bad = |t: &&Track| match t.seg {
        Seg::Line { a, b } => {
            let (x, y) = ((b.x.0 - a.x.0).abs(), (b.y.0 - a.y.0).abs());
            x > 2 && y > 2 && (x - y).abs() > 4
        }
        Seg::Arc { .. } => false,
    };
    b.tracks.values().filter(bad).count()
}
fn routed() -> Session {
    let mut s = Session::new(samples::divider());
    s.execute("route.auto", &json!({})).unwrap();
    assert_eq!(open(board_of(&s)), 0);
    s
}
/// A project with real parts, if it is on this machine.
fn real() -> Option<Session> {
    // A larger board to try, if there is one: CC_PROJECT=<project folder>.
    let dir = std::env::var("CC_PROJECT").unwrap_or_default();
    let mut s = Session::new(Project::default());
    match s.execute("project.open", &json!({"path": dir})) {
        Ok(_) => Some(s),
        Err(e) => {
            eprintln!("skipped: {}", e.message);
            None
        }
    }
}
fn dice(n: &mut u64) -> i64 {
    *n ^= *n << 13;
    *n ^= *n >> 7;
    *n ^= *n << 17;
    (*n >> 20) as i64
}

#[test]
fn tracks_follow_a_part_and_undo_takes_one_step() {
    let mut s = routed();
    let before = s.project().clone();
    let depth = s.undo_depth();
    let id = part(board_of(&s), "R1");
    let by = Pt::mm(2.0, 1.0);
    let v = s
        .execute(
            "edit.move",
            &json!({"items": [Item::Footprint(id)], "by": by}),
        )
        .unwrap();
    assert!(v.get("left_behind").is_none(), "{v}");
    assert_eq!((open(board_of(&s)), askew(board_of(&s))), (0, 0));
    assert_ne!(board_of(&s).tracks, before.board.as_ref().unwrap().tracks);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!((s.undo_depth(), s.project()), (depth, &before));
    // Without the tracks nothing but the part moves, and the reply says what lost its track.
    let q = json!({"items": [Item::Footprint(id)], "by": by, "tracks": false});
    let v = s.execute("board.shift", &q).unwrap();
    assert!(!v["left_behind"].as_array().unwrap().is_empty());
    assert_eq!(board_of(&s).tracks, before.board.as_ref().unwrap().tracks);
    assert!(open(board_of(&s)) > 0);
}
#[test]
fn every_way_to_move_a_part_keeps_the_connections() {
    let first = routed();
    let id = part(board_of(&first), "R1");
    let at = board_of(&first).footprints[&id].at;
    let item = json!([Item::Footprint(id)]);
    for (cmd, q) in [
        (
            "board.move",
            json!({"id": id, "to": at + Pt::mm(-1.5, 2.5)}),
        ),
        ("board.rotate", json!({"id": id})),
        ("board.shift", json!({"items": item, "quarter_turns": 2})),
        (
            "board.shift",
            json!({"items": item, "quarter_turns": 3, "by": Pt::mm(1.0, 1.0)}),
        ),
    ] {
        let mut s = first.clone();
        s.execute(cmd, &q).unwrap();
        assert_eq!(
            (open(board_of(&s)), askew(board_of(&s))),
            (0, 0),
            "{cmd} {q}"
        );
    }
}
#[test]
fn random_moves_never_cut_a_connection() {
    let mut all = vec![routed()];
    if let Some(mut s) = real() {
        // Without the copper areas, whose fill hides a cut.
        let zones: Vec<_> = board_of(&s).zones.keys().map(|z| Item::Zone(*z)).collect();
        s.execute("edit.delete", &json!({"items": zones})).unwrap();
        s.execute("route.unroute", &json!({})).unwrap();
        s.execute("route.auto", &json!({})).unwrap();
        all.push(s);
    }
    // The same again with a part of the copper locked.
    for i in 0..all.len() {
        let mut s = all[i].clone();
        let b = board_of(&s);
        let tracks = b.tracks.keys().step_by(5).map(|t| Item::Track(*t));
        let vias = b.vias.keys().step_by(3).map(|v| Item::Via(*v));
        let q = json!({"items": tracks.chain(vias).collect::<Vec<_>>(), "locked": true});
        s.execute("edit.lock", &q).unwrap();
        all.push(s);
    }
    let mut n = 0x1234_5678_9ABC_u64;
    for first in all {
        let was = open(board_of(&first));
        let crooked = askew(board_of(&first));
        let ids: Vec<_> = board_of(&first).footprints.keys().copied().collect();
        for round in 0..60 {
            let mut s = first.clone();
            // Several moves in a row, of one part or a few.
            for _ in 0..3 {
                let b = board_of(&s);
                let mut items: BTreeSet<Item> = (0..1 + dice(&mut n) % 3)
                    .map(|_| Item::Footprint(ids[dice(&mut n) as usize % ids.len()]))
                    .collect();
                items.retain(|i| matches!(i, Item::Footprint(id) if !b.footprints[id].locked));
                if round % 3 == 0 {
                    // With some of the tracks and vias picked too.
                    let free = b.tracks.iter().filter(|t| !t.1.locked);
                    items.extend(free.step_by(3).map(|t| Item::Track(*t.0)));
                    let free = b.vias.iter().filter(|v| !v.1.locked);
                    items.extend(free.step_by(2).map(|v| Item::Via(*v.0)));
                }
                if items.is_empty() {
                    continue;
                }
                let by = Pt::new(
                    (dice(&mut n) % 80 - 40) * 100_000,
                    (dice(&mut n) % 80 - 40) * 100_000,
                );
                let q = json!({"items": items, "by": by, "quarter_turns": if round % 3 == 1 { dice(&mut n) % 4 } else { 0 }});
                let v = s.execute("board.shift", &q).unwrap();
                assert_eq!(v["left_behind"], json!([]), "round {round}");
                assert!(v["opened"].is_null(), "round {round}: {v}");
                let b = board_of(&s);
                assert!(
                    open(b) <= was,
                    "round {round}: {} open, {was} before",
                    open(b)
                );
                assert!(askew(b) <= crooked, "round {round}: {}", askew(b));
            }
        }
    }
}
#[test]
fn a_group_keeps_the_tracks_between_its_parts() {
    let mut s = routed();
    let b = board_of(&s);
    let items: Vec<_> = b.footprints.keys().map(|id| Item::Footprint(*id)).collect();
    let tracks = b.tracks.clone();
    let by = Pt::mm(3.0, -2.0);
    s.execute("edit.move", &json!({"items": items, "by": by}))
        .unwrap();
    let ends = |t: &Track| match t.seg {
        Seg::Line { a, b } => (a, b),
        Seg::Arc { a, b, .. } => (a, b),
    };
    let now = &board_of(&s).tracks;
    assert_eq!(now.len(), tracks.len());
    for (id, t) in &tracks {
        let (a, z) = ends(t);
        assert_eq!(ends(&now[id]), (a + by, z + by));
    }
}
#[test]
fn many_drags_leave_few_tracks() {
    let mut s = routed();
    let id = part(board_of(&s), "R1");
    let first = board_of(&s).tracks.len();
    let mut n = 0x4242_4242_u64;
    let mut most = 0;
    for _ in 0..500 {
        let by = [0, 1].map(|_| (dice(&mut n) % 9 - 4) * 500_000);
        let q = json!({"items": [Item::Footprint(id)], "by": Pt::new(by[0], by[1])});
        s.execute("board.shift", &q).unwrap();
        most = most.max(board_of(&s).tracks.len());
    }
    println!("{first} tracks, at most {most} during 500 drags");
    assert_eq!(open(board_of(&s)), 0);
    // 64 without joining; short pieces that turn away stay, since taking them out can cut the next drag.
    assert!(most <= 2 * first + 8, "{first} {most}");
}
#[test]
fn locked_and_flipped_copper_is_not_left_silently() {
    let mut s = routed();
    let id = part(board_of(&s), "R1");
    let tracks: Vec<_> = board_of(&s)
        .tracks
        .keys()
        .map(|t| Item::Track(*t))
        .collect();
    s.execute("edit.lock", &json!({"items": tracks, "locked": true}))
        .unwrap();
    let old = board_of(&s).tracks.clone();
    s.execute(
        "edit.move",
        &json!({"items": [Item::Footprint(id)], "by": Pt::mm(1.0, 2.0)}),
    )
    .unwrap();
    // The locked tracks are where they were, and new ones reach for the pads.
    let b = board_of(&s);
    assert!(old.iter().all(|(id, t)| b.tracks.get(id) == Some(t)));
    assert_eq!(open(b), 0);
    // A pad on the other side cannot keep its track.
    if b.footprints[&id]
        .footprint
        .pads
        .iter()
        .all(|p| p.drill.is_none())
    {
        let v = s.execute("board.flip", &json!({"id": id})).unwrap();
        assert!(!v["left_behind"].as_array().unwrap().is_empty(), "{v}");
    }
}
#[test]
fn a_move_into_other_copper_is_reported() {
    let mut s = routed();
    let b = board_of(&s);
    let (a, z) = (part(b, "R1"), part(b, "R2"));
    let by = b.footprints[&z].at - b.footprints[&a].at + Pt::mm(0.4, 0.0);
    let q = json!({"items": [Item::Footprint(a)], "by": by});
    let v = s.execute("board.shift", &q).unwrap();
    assert!(!v["clashes"].as_array().unwrap().is_empty());
    assert_eq!(v["overlaps"].as_array().unwrap().len(), 1, "{v}");
    let bad = json!({"items": [Item::Footprint(a)], "quarter_turns": 4});
    assert!(s.execute("board.shift", &bad).is_err());
}
/// `n` ICs with three small parts each.
fn many(n: usize) -> Session {
    let pad = |k: usize, x: f64, y: f64| Pad {
        number: k.to_string(),
        at: Pt::mm(x, y),
        rot: Angle(0),
        size: Pt::mm(0.6, 0.6),
        shape: PadShape::Rect,
        drill: None,
        layers: vec![F_CU],
        margin: Default::default(),
    };
    let chip = Footprint {
        pads: (0..8)
            .map(|k| {
                pad(
                    k + 1,
                    if k < 4 { -2.5 } else { 2.5 },
                    (k % 4) as f64 * 1.27 - 1.9,
                )
            })
            .collect(),
        ..Default::default()
    };
    let small = Footprint {
        pads: vec![pad(1, -0.8, 0.0), pad(2, 0.8, 0.0)],
        ..Default::default()
    };
    let mut p = Project::default();
    let mut b = Board {
        layers: samples::divider().board.unwrap().layers,
        ..Default::default()
    };
    let mut sheet = Sheet::default();
    let mut add = |name: String, f: &Footprint, at: Pt, nets: Vec<(usize, String)>| {
        let id = SymbolId::new();
        let y = Symbol {
            part: PartId(1),
            designator: name.clone(),
            at,
            rot: Angle(0),
            mirror: false,
            fields: Default::default(),
            spice_override: None,
            unit: 0,
        };
        sheet.symbols.insert(id, y);
        let nets = nets
            .into_iter()
            .map(|(k, n)| (k.to_string(), NetName(n)))
            .collect();
        let placed = Placed {
            symbol: Some(id),
            designator: name,
            footprint: f.clone(),
            at: Pt::default(),
            rot: Angle(0),
            back: false,
            locked: false,
            nets,
            not_fitted: false,
            value: String::new(),
        };
        b.footprints.insert(FootprintId::new(), placed);
    };
    for i in 0..n {
        let at = Pt::mm((i % 5) as f64 * 60.0, (i / 5) as f64 * 60.0);
        let mut nets = vec![(1, "VCC".into()), (4, "GND".into())];
        nets.push((5, format!("L{i}")));
        nets.push((8, format!("L{}", i + 1)));
        nets.push((2, format!("A{i}")));
        nets.push((3, format!("B{i}")));
        add(format!("U{}", i + 1), &chip, at, nets);
        let two = |a: &str, z: &str| vec![(1, a.to_string()), (2, z.to_string())];
        add(
            format!("C{}", i + 1),
            &small,
            at + Pt::mm(10.0, 0.0),
            two("VCC", "GND"),
        );
        add(
            format!("R{}", 2 * i + 1),
            &small,
            at + Pt::mm(10.0, 10.0),
            two(&format!("A{i}"), "GND"),
        );
        add(
            format!("R{}", 2 * i + 2),
            &small,
            at + Pt::mm(10.0, 20.0),
            two(&format!("B{i}"), "VCC"),
        );
    }
    p.root = SheetId(1);
    p.sheets.insert(p.root, sheet);
    p.board = Some(b);
    Session::new(p)
}
fn everything(b: &Board) -> BTreeSet<FootprintId> {
    b.footprints.keys().copied().collect()
}
#[test]
fn parts_are_arranged_by_group_without_overlaps() {
    let mut s = many(25);
    s.execute(
        "board.outline",
        &json!({"width": 80_000_000, "height": 60_000_000}),
    )
    .unwrap();
    s.execute("board.arrange", &json!({"items": everything(board_of(&s)).into_iter().map(Item::Footprint).collect::<Vec<_>>()})).unwrap();
    let b = board_of(&s);
    assert_eq!(overlaps(b, &everything(b)), []);
    let at = |n: &str| middle(&b.footprints[&part(b, n)]);
    assert!(b.footprints.values().all(|f| world(f).0.x > Nm::mm(80.0)));
    for i in [1, 9, 25] {
        let far = cc_geom::dist(at(&format!("U{i}")), at(&format!("C{i}"))) / 1e6;
        assert!(far < 10.0, "C{i} is {far} mm from its IC");
    }
    // A second run finds nothing to change.
    let depth = s.undo_depth();
    let v = s.execute("board.arrange", &json!({})).unwrap();
    assert_eq!((v["arranged"].as_u64(), s.undo_depth()), (Some(100), depth));
}
#[test]
fn a_supply_capacitor_belongs_to_an_ic_not_to_a_connector() {
    // C2 is drawn beside J2, which has both of its supply nets too.
    let mut p = Project::clone(many(2).project());
    let b = p.board.as_mut().unwrap();
    let id = part(b, "U2");
    b.footprints.get_mut(&id).unwrap().designator = "J2".into();
    let b = p.board.as_ref().unwrap();
    let group_of = |n: &str| {
        let id = part(b, n);
        let all = groups::groups(&p);
        all.into_iter()
            .find(|g| g.parts.contains(&id))
            .unwrap()
            .anchor
    };
    assert_eq!(group_of("C2"), Some(part(b, "U1")));
    assert_eq!(group_of("R3"), Some(part(b, "J2")));
}
#[test]
fn a_hundred_parts_are_placed_inside_the_board() {
    let mut s = many(25);
    s.execute(
        "board.outline",
        &json!({"width": 80_000_000, "height": 60_000_000}),
    )
    .unwrap();
    s.execute("board.arrange", &json!({})).unwrap();
    // A keepout and a locked part stay free.
    let ring = [
        Pt::mm(30.0, 20.0),
        Pt::mm(45.0, 20.0),
        Pt::mm(45.0, 35.0),
        Pt::mm(30.0, 35.0),
    ];
    s.execute(
        "zone.set",
        &json!({"layers": [0], "outline": ring, "keepout": true}),
    )
    .unwrap();
    let u1 = part(board_of(&s), "U1");
    s.execute("board.move", &json!({"id": u1, "to": Pt::mm(10.0, 10.0)}))
        .unwrap();
    s.execute(
        "edit.lock",
        &json!({"items": [Item::Footprint(u1)], "locked": true}),
    )
    .unwrap();
    let mut twin = s.clone();
    let t = std::time::Instant::now();
    let v = s.execute("board.place", &json!({})).unwrap();
    eprintln!("100 parts: {:?} {v}", t.elapsed());
    let b = board_of(&s);
    assert_eq!(
        (v["placed"].as_u64(), &v["unplaced"]),
        (Some(99), &json!([]))
    );
    assert_eq!(overlaps(b, &everything(b)), []);
    let edge = edges(b);
    for f in b.footprints.values() {
        assert!(
            corners(f).iter().all(|q| inside(&edge, *q)),
            "{}",
            f.designator
        );
        let (lo, hi) = world(f);
        let clear =
            hi.x <= ring[0].x || lo.x >= ring[1].x || hi.y <= ring[0].y || lo.y >= ring[2].y;
        assert!(clear, "{} is in the keepout", f.designator);
    }
    assert_eq!(b.footprints[&u1].at, Pt::mm(10.0, 10.0));
    // 75 connections besides the power nets.
    assert!(v["connections_mm"].as_f64().unwrap() < 75.0 * 8.0, "{v}");
    twin.execute("board.place", &json!({})).unwrap();
    assert_eq!(twin.project(), s.project(), "the same again");
}
#[test]
fn placing_can_be_cancelled_and_says_what_did_not_fit() {
    let mut s = many(10);
    assert!(s.execute("board.place", &json!({})).is_err(), "no outline");
    s.execute(
        "board.outline",
        &json!({"width": 15_000_000, "height": 15_000_000}),
    )
    .unwrap();
    let before = s.project().clone();
    let access = Access::default();
    access.cancel.cancel();
    let e = s
        .execute_with("board.place", &json!({}), &access)
        .unwrap_err();
    assert_eq!((e.code.as_str(), s.project()), ("cancelled", &before));
    let v = s.execute("board.place", &json!({})).unwrap();
    let left = v["unplaced"].as_array().unwrap().len();
    assert!(left > 0 && left < 40, "{v}");
    let b = board_of(&s);
    assert_eq!(overlaps(b, &everything(b)), []);
}
#[test]
fn a_connector_goes_to_an_edge() {
    let Some(mut s) = real() else { return };
    s.execute("route.unroute", &json!({})).unwrap();
    let v = s.execute("board.place", &json!({})).unwrap();
    eprintln!("real: {v}");
    let b = board_of(&s);
    let edge = edges(b);
    for f in b.footprints.values().filter(|f| groups::is_connector(f)) {
        let (lo, hi) = world(f);
        let half = (hi.x - lo.x).min(hi.y - lo.y).0 as f64 / 2.0;
        let d = edge
            .iter()
            .map(|(a, z)| cc_geom::dist_pt_seg(middle(f), *a, *z));
        let d = d.fold(f64::MAX, f64::min) - half;
        assert!(
            d < 1.5e6,
            "{} is {} mm from the edge",
            f.designator,
            d / 1e6
        );
    }
}
#[test]
fn the_opening_of_a_connector_faces_the_edge() {
    // The pads sit at one end of a long body, as on a barrel jack.
    let mut p = Project::clone(many(1).project());
    let b = p.board.as_mut().unwrap();
    let id = part(b, "U1");
    let f = b.footprints.get_mut(&id).unwrap();
    f.designator = "J1".into();
    let v = [(-3.0, -3.0), (12.0, -3.0), (12.0, 3.0), (-3.0, 3.0)];
    f.footprint.drawings.push(Drawing {
        layer: LayerId(46),
        width: Nm(50_000),
        kind: DrawingKind::Poly(Poly {
            outer: v.map(|(x, y)| Pt::mm(x, y)).to_vec(),
            holes: vec![],
        }),
    });
    let mut s = Session::new(p);
    let size = json!({"width": 60_000_000, "height": 50_000_000});
    s.execute("board.outline", &size).unwrap();
    s.execute("board.place", &json!({})).unwrap();
    let b = board_of(&s);
    let f = &b.footprints[&id];
    let mouth = cc_geom::place(Pt::mm(12.0, 0.0), f.at, f.rot, f.back);
    let d = edges(b).into_iter();
    let d = d.map(|(a, z)| cc_geom::dist_pt_seg(mouth, a, z));
    let d = d.fold(f64::MAX, f64::min) / 1e6;
    assert!(d < 1.5, "the opening is {d} mm from the edge");
}
#[test]
fn only_new_parts_are_arranged_by_an_update() {
    let Some(mut s) = real() else { return };
    let b = board_of(&s);
    let name = b
        .footprints
        .values()
        .find(|f| !f.locked && f.symbol.is_some())
        .unwrap()
        .designator
        .clone();
    let id = part(b, &name);
    s.execute("edit.delete", &json!({"items": [Item::Footprint(id)]}))
        .unwrap();
    let was = board_of(&s).footprints.clone();
    s.execute("board.update_from_schematic", &json!({}))
        .unwrap();
    let b = board_of(&s);
    assert_eq!(b.footprints.len(), was.len() + 1);
    assert!(was.iter().all(|(id, f)| b.footprints[id] == *f));
    let new = part(b, &name);
    assert_eq!(overlaps(b, &[new].into()), []);
    assert!(!inside(&edges(b), middle(&b.footprints[&new])));
}
/// How long one frame of a drag takes: `cargo test --release -p cc-engine --lib one_step -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn one_step_of_a_drag() {
    // 500 parts and 20000 tracks, a third of them on one net that the parts are on too.
    let mut s = many(125);
    s.execute("board.arrange", &json!({})).unwrap();
    let mut p = (**s.project()).clone();
    let b = p.board.as_mut().unwrap();
    for i in 0..20_000_i64 {
        let a = Pt::new((i % 80) * 1_500_000, (i / 80) * 1_500_000);
        let name = if i % 3 == 0 {
            "VCC".into()
        } else {
            format!("T{i}")
        };
        let seg = Seg::Line {
            a,
            b: a + Pt::mm(1.0, 0.0),
        };
        let (net, width) = (Some(NetName(name)), Nm(200_000));
        b.tracks.insert(
            TrackId::new(),
            Track {
                net,
                layer: F_CU,
                width,
                seg,
                locked: false,
            },
        );
    }
    let s = Session::new(p);
    let b = board_of(&s);
    eprintln!(
        "{} parts, {} tracks, {} vias, {} zones",
        b.footprints.len(),
        b.tracks.len(),
        b.vias.len(),
        b.zones.len()
    );
    for id in b.footprints.keys().step_by(b.footprints.len() / 5 + 1) {
        let mut copy = s.clone();
        let t = std::time::Instant::now();
        let q = json!({"items": [Item::Footprint(*id)], "by": Pt::mm(0.5, 0.3)});
        let v = copy.execute("board.shift", &q);
        eprintln!("{:?} {}", t.elapsed(), v.is_ok());
    }
}

#[test]
fn a_move_without_its_tracks_says_what_it_cut() {
    let mut s = routed();
    let id = *board_of(&s).footprints.keys().next().unwrap();
    let q = json!({"items": [Item::Footprint(id)], "by": Pt::mm(3.0, 3.0), "tracks": false});
    let v = s.execute("board.shift", &q).unwrap();
    assert!(!v["opened"].as_array().unwrap().is_empty(), "{v}");
}
