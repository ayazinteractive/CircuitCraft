//! Arrays, swapping, the grid, dimensions and thermal vias.
use crate::Session;
use cc_model::*;
use serde_json::{Value, json};

fn ok(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p)
        .unwrap_or_else(|e| panic!("{id}: {}", e.message))
}
fn no(s: &mut Session, id: &str, p: Value, field: &str) -> String {
    let before = s.project().clone();
    let e = s.execute(id, &p).unwrap_err();
    assert_eq!(e.field.as_deref(), Some(field), "{}", e.message);
    assert!(std::sync::Arc::ptr_eq(&before, s.project()));
    e.message
}
fn board(s: &Session) -> &Board {
    s.project().board.as_ref().unwrap()
}
fn part(s: &Session, name: &str) -> (FootprintId, Placed) {
    let mut all = board(s).footprints.iter();
    let x = all.find(|x| x.1.designator == name).unwrap();
    (*x.0, x.1.clone())
}
fn errors(s: &mut Session) -> Vec<Value> {
    let f = ok(s, "drc.run", json!({}))["findings"].clone();
    let all = f.as_array().unwrap().iter();
    all.filter(|f| f["severity"] == "Error").cloned().collect()
}
fn routed() -> Session {
    let mut s = Session::new(samples::divider());
    ok(&mut s, "route.auto", json!({}));
    s
}
fn open(s: &Session) -> usize {
    cc_net::ratsnest(board(s)).len()
}
const R1: &str = "R1";

/// Places a QFN with 16 pins and an exposed pad of 3.2 x 2.4 mm at an angle on an empty board of 40 x 30 mm.
fn qfn(back: bool, rot: i32) -> Session {
    let mut s = Session::new(samples::divider());
    let mut p = (**s.project()).clone();
    let b = p.board.as_mut().unwrap();
    let (id, mut f) = b.footprints.pop_first().unwrap();
    (b.footprints, b.tracks, b.vias) = Default::default();
    let pad = |n: usize, at: Pt, size: Pt| Pad {
        number: n.to_string(),
        at,
        rot: Angle(0),
        size,
        shape: PadShape::Rect,
        drill: None,
        layers: vec![F_CU, F_MASK, F_PASTE],
        margin: Default::default(),
    };
    let side = |i: usize| (i % 8) as f64 * 0.5 - 1.75;
    f.footprint.pads = (0..16)
        .map(|i| {
            let y = if i < 8 { 2.4 } else { -2.4 };
            pad(i + 1, Pt::mm(side(i), y), Pt::mm(0.25, 0.8))
        })
        .chain([pad(17, Pt::default(), Pt::mm(3.2, 2.4))])
        .collect();
    f.footprint.drawings.clear();
    (f.designator, f.at, f.rot, f.back) = ("U1".into(), Pt::mm(20.0, 15.0), Angle(rot), back);
    f.nets = [("17".to_string(), NetName("0".into()))].into();
    b.footprints.insert(id, f);
    s = Session::new(p);
    s
}
#[test]
fn thermal_vias_are_clean_and_replaced_by_the_next_run() {
    for (back, rot) in [(false, 0), (true, 90_000), (false, 30_000), (true, 200_000)] {
        let mut s = qfn(back, rot);
        let pads = super::exposed_pads(&part(&s, "U1").1.footprint)
            .iter()
            .map(|p| p.number.clone())
            .collect::<Vec<_>>();
        assert_eq!(pads, ["17"]);
        let r = ok(&mut s, "pour.thermal", json!({"id": "U1"}));
        assert_eq!(
            (&r["vias"], &r["columns"], &r["rows"]),
            (&json!(6), &json!(3), &json!(2)),
            "{r}"
        );
        assert!(r["note"].as_str().unwrap().contains("No copper zone"));
        let layer = if back { F_CU } else { B_CU };
        ok(&mut s, "pour.create", json!({"net": "0", "layer": layer}));
        // Again, other numbers: the first ones go.
        let r = ok(
            &mut s,
            "pour.thermal",
            json!({"id": "U1", "count": 4, "pitch": 1_300_000}),
        );
        assert!(
            r["note"].is_null() && r["vias"] == 4 && r["rows"] == 2,
            "{r}"
        );
        assert_eq!(board(&s).vias.len(), 4);
        ok(&mut s, "pour.fill", json!({}));
        assert_eq!(errors(&mut s), Vec::<Value>::new());
        // They carry the net to the zone and follow the part.
        assert_eq!(open(&s), 0);
        ok(
            &mut s,
            "board.shift",
            json!({"items": [{"Footprint": "U1"}], "by": {"x": 2_000_000, "y": 0}}),
        );
        ok(&mut s, "pour.fill", json!({}));
        assert_eq!((errors(&mut s), open(&s)), (vec![], 0));
        let near = |v: &Via| cc_geom::dist(v.at, Pt::mm(22.0, 15.0)) < 1.6e6;
        assert!(board(&s).vias.values().all(near));
    }
}
#[test]
fn thermal_vias_leave_out_what_is_taken_and_refuse_in_words() {
    let mut s = qfn(false, 0);
    let path = [Pt::mm(18.8, 10.0), Pt::mm(18.8, 20.0)];
    ok(
        &mut s,
        "route.track",
        json!({"layer": 31, "net": "in", "path": path}),
    );
    let r = ok(&mut s, "pour.thermal", json!({"id": "U1", "pad": "17"}));
    assert_eq!((&r["vias"], &r["left_out"]), (&json!(4), &json!(2)), "{r}");
    assert_eq!(errors(&mut s), Vec::<Value>::new());
    for (q, field, want) in [
        (json!({"count": 50}), "count", "at most 6"),
        (json!({"drill": 200_000}), "drill", "at least 0.4 mm"),
        (json!({"pitch": 500_000}), "pitch", "0.65 mm"),
        (json!({"pad": "1"}), "pad", "no net"),
        (json!({"pad": "99"}), "pad", "no pad 99"),
        (json!({"size": 4_000_000}), "id", "does not fit"),
    ] {
        let mut q = q;
        q["id"] = json!("U1");
        let m = no(&mut s, "pour.thermal", q, field);
        assert!(m.contains(want), "{m}");
    }
}

#[test]
fn parts_are_arranged_swapped_and_put_on_the_grid_with_their_tracks() {
    let mut s = routed();
    let was = open(&s);
    let (a, b) = (part(&s, R1).1, part(&s, "D1").1);
    let r = ok(
        &mut s,
        "board.swap",
        json!({"items": [{"Footprint": R1}, {"Footprint": "D1"}]}),
    );
    let (x, y) = (part(&s, R1).1, part(&s, "D1").1);
    assert_eq!((x.at, x.rot, y.at, y.rot), (b.at, b.rot, a.at, a.rot));
    assert!(r["clashes"].is_array());
    // A cut connection is never silent.
    assert!(open(&s) <= was || r["opened"].is_array());
    no(
        &mut s,
        "board.swap",
        json!({"items": [{"Footprint": R1}]}),
        "items",
    );

    let mut s = routed();
    ok(
        &mut s,
        "board.shift",
        json!({"items": [{"Footprint": R1}], "by": {"x": 130_000, "y": -70_000}, "angle": 45_000}),
    );
    assert_eq!(part(&s, R1).1.rot.0, 45_000);
    let r = ok(
        &mut s,
        "board.snap",
        json!({"items": [{"Footprint": R1}], "grid": 500_000}),
    );
    let at = part(&s, R1).1.at;
    assert!(r["moved"] == 1 && at.x.0 % 500_000 == 0 && at.y.0 % 500_000 == 0);

    let mut s = Session::new(samples::divider());
    let items = ["R1", "R2", "D1"].map(|n| json!({"Footprint": n}));
    let first = part(&s, "R1").1.at;
    ok(
        &mut s,
        "board.array",
        json!({"items": items, "grid": {"columns": 2, "step": Pt::mm(8.0, 6.0)}}),
    );
    assert_eq!(part(&s, "R2").1.at, first + Pt::mm(8.0, 0.0));
    assert_eq!(part(&s, "D1").1.at, first + Pt::mm(0.0, 6.0));
    let center = first - Pt::mm(10.0, 0.0);
    let turn = part(&s, "R2").1.rot.0;
    ok(
        &mut s,
        "board.array",
        json!({"items": items, "circle": {"center": center, "angle": 180_000}}),
    );
    // Counterclockwise on the screen is up.
    let r2 = part(&s, "R2").1;
    assert_eq!(
        (r2.at, r2.rot.0),
        (center - Pt::mm(0.0, 10.0), (turn + 90_000) % 360_000)
    );
    assert_eq!(part(&s, "D1").1.at, center - Pt::mm(10.0, 0.0));
    let m = no(
        &mut s,
        "board.array",
        json!({"items": items, "copies": true, "grid": {"columns": 2, "rows": 1, "step": Pt::mm(1.0, 1.0)}}),
        "items",
    );
    assert!(m.contains("schematic"), "{m}");
    no(&mut s, "board.array", json!({"items": items}), "grid");
}
#[test]
fn holes_and_vias_are_repeated() {
    let mut s = Session::new(samples::divider());
    let hole = ok(
        &mut s,
        "board.hole",
        json!({"at": Pt::mm(4.0, 4.0), "drill": 3_200_000}),
    )["id"]
        .clone();
    let undo = s.undo_depth();
    let r = ok(
        &mut s,
        "board.array",
        json!({"items": [{"Footprint": hole}], "copies": true, "grid": {"columns": 2, "rows": 2, "step": Pt::mm(32.0, 22.0)}}),
    );
    assert_eq!(r["items"].as_array().unwrap().len(), 3);
    assert_eq!(s.undo_depth(), undo + 1);
    assert_eq!(part(&s, "H4").1.at, Pt::mm(36.0, 26.0));
    let via = ok(
        &mut s,
        "route.via",
        json!({"at": Pt::mm(25.0, 15.0), "net": "0"}),
    )["id"]
        .clone();
    ok(
        &mut s,
        "board.array",
        json!({"items": [{"Via": via}], "copies": true, "circle": {"center": Pt::mm(20.0, 15.0), "count": 8}}),
    );
    let vias = &board(&s).vias;
    assert_eq!(vias.len(), 8);
    let round = |v: &Via| (cc_geom::dist(v.at, Pt::mm(20.0, 15.0)) - 5e6).abs() < 2.0;
    assert!(vias.values().all(round));
    assert!(vias.values().any(|v| v.at == Pt::mm(20.0, 10.0)));
}

fn figures(s: &Session) -> Vec<String> {
    let b = board(s);
    let own = b.dimensions.iter().flat_map(|d| &d.drawings);
    let text = own.filter_map(|id| match &b.drawings[id].kind {
        DrawingKind::Text { text, .. } => Some(text.clone()),
        _ => None,
    });
    text.collect()
}
#[test]
fn dimensions_follow_what_they_measure() {
    let mut s = Session::new(samples::divider());
    let layers = board(&s).layers.len();
    let r1 = part(&s, R1).1.at;
    let q = json!({"kind": "horizontal", "from": Pt::default(), "to": r1, "at": Pt::mm(0.0, -3.0)});
    let r = ok(&mut s, "board.dimension", q);
    assert_eq!(
        (r["from"].as_str(), r["to"].as_str()),
        (Some("corner of the board"), Some("origin of R1"))
    );
    assert_eq!(r["value"], r1.x.0);
    assert_eq!(board(&s).layers.len(), layers + 1);
    let wide = json!({"kind": "aligned", "from": Pt::default(), "to": Pt::mm(40.0, 0.0), "at": Pt::mm(0.0, -6.0), "layer": 37});
    ok(&mut s, "board.dimension", wide);
    assert_eq!(board(&s).layers.len(), layers + 1);
    assert_eq!(figures(&s)[1], "40.00 mm");
    ok(
        &mut s,
        "board.shift",
        json!({"items": [{"Footprint": R1}], "by": Pt::mm(1.5, 1.0)}),
    );
    let want = format!("{:.2} mm", r1.x.to_mm() + 1.5);
    assert_eq!(figures(&s)[0], want);
    // One undo takes back the move and the figure.
    ok(&mut s, "edit.undo", json!({}));
    assert_eq!(figures(&s)[0], format!("{:.2} mm", r1.x.to_mm()));
    ok(
        &mut s,
        "board.outline",
        json!({"width": 55_000_000, "height": 30_000_000}),
    );
    assert_eq!(figures(&s)[1], "55.00 mm");

    // The figure dragged further away takes its lines along.
    let d = board(&s).dimensions[1].clone();
    let text = *d.drawings.last().unwrap();
    ok(
        &mut s,
        "edit.move",
        json!({"items": [{"BoardShape": text}], "by": Pt::mm(0.0, -2.0)}),
    );
    assert_eq!(board(&s).dimensions[1].line, d.line - Pt::mm(0.0, 2.0));
    // Everything together: nothing changes but the place.
    let all: Vec<Value> = d
        .drawings
        .iter()
        .map(|i| json!({"BoardShape": i}))
        .collect();
    ok(&mut s, "edit.delete", json!({"items": all[..1]}));
    assert_eq!(board(&s).dimensions.len(), 1);
    assert!(!board(&s).drawings.contains_key(&text));
    let r = ok(&mut s, "edit.delete", json!({"items": [{"Footprint": R1}]}));
    assert_eq!(r["dimensions_removed"], 1);
    assert!(board(&s).dimensions.is_empty() && board(&s).drawings.is_empty());
}
#[test]
fn radius_and_hole_dimensions() {
    let mut s = Session::new(samples::divider());
    let hole = ok(
        &mut s,
        "board.hole",
        json!({"at": Pt::mm(20.0, 25.0), "drill": 3_200_000}),
    )["id"]
        .clone();
    let circle = json!({"Circle": {"c": Pt::mm(30.0, 20.0), "r": 4_000_000}});
    let circle = ok(&mut s, "board.shape", json!({"layer": 37, "kind": circle}))["id"].clone();
    let at = Pt::mm(38.0, 26.0);
    for (kind, from) in [("hole", Pt::mm(20.5, 25.0)), ("radius", Pt::mm(34.0, 20.0))] {
        ok(
            &mut s,
            "board.dimension",
            json!({"kind": kind, "from": from, "at": at}),
        );
    }
    assert_eq!(figures(&s), ["D3.20 mm", "R4.00 mm"]);
    let bigger = json!({"Circle": {"c": Pt::mm(30.0, 20.0), "r": 5_000_000}});
    ok(
        &mut s,
        "board.shape",
        json!({"id": circle, "layer": 37, "kind": bigger}),
    );
    assert_eq!(figures(&s)[1], "R5.00 mm");
    let hole = json!([{ "Footprint": hole }]);
    ok(&mut s, "edit.lock", json!({"items": hole, "locked": false}));
    ok(&mut s, "edit.delete", json!({"items": hole}));
    assert_eq!(figures(&s), ["R5.00 mm"]);
    for (q, field) in [
        (
            json!({"kind": "hole", "from": Pt::mm(5.0, 28.0), "at": at}),
            "from",
        ),
        (json!({"kind": "aligned", "from": at, "at": at}), "to"),
        (
            json!({"kind": "vertical", "from": at, "to": at, "at": at}),
            "to",
        ),
        (
            json!({"kind": "aligned", "from": at, "to": Pt::default(), "at": at, "layer": 0}),
            "layer",
        ),
    ] {
        no(&mut s, "board.dimension", q, field);
    }
}
#[test]
fn a_dimension_is_saved_and_a_board_without_one_is_written_as_before() {
    let mut s = Session::new(samples::divider());
    let text = |s: &Session| serde_json::to_string(board(s)).unwrap();
    assert!(!text(&s).contains("dimensions"));
    let q = json!({"kind": "vertical", "from": Pt::default(), "to": Pt::mm(0.0, 30.0), "at": Pt::mm(-3.0, 0.0)});
    ok(&mut s, "board.dimension", q);
    let back: Board = serde_json::from_str(&text(&s)).unwrap();
    assert_eq!(back, *board(&s));
}
#[test]
fn a_reply_says_once_that_zones_wait() {
    let mut s = routed();
    ok(&mut s, "pour.create", json!({"net": "0", "layer": 31}));
    ok(&mut s, "pour.fill", json!({}));
    let text =
        json!({"Text": {"at": Pt::mm(9.0, 9.0), "text": "A", "height": 1_000_000, "rot": 0}});
    // Silkscreen takes no copper away.
    let r = ok(&mut s, "board.shape", json!({"layer": 37, "kind": text}));
    assert!(r["stale_zones"].is_null() && !crate::zones_wait(s.project()));
    let by = json!({"items": [{"Footprint": R1}], "by": {"x": 100_000, "y": 0}});
    let r = ok(&mut s, "board.shift", by.clone());
    assert!(r["stale_zones"].as_str().unwrap().contains("pour.fill"));
    assert!(ok(&mut s, "board.shift", by.clone())["stale_zones"].is_null());
    assert!(ok(&mut s, "drc.run", json!({}))["stale_zones"].is_string());
    let r = s
        .batch(&[
            ("board.shift".into(), by.clone()),
            ("pour.fill".into(), json!({})),
            ("board.shift".into(), by),
            ("pour.fill".into(), json!({})),
        ])
        .unwrap();
    assert!(r.iter().all(|v| v["stale_zones"].is_null()));
}
#[test]
fn tracks_and_vias_are_changed_in_place_and_followed() {
    let mut s = Session::new(samples::divider());
    let mut p = (**s.project()).clone();
    let b = p.board.as_mut().unwrap();
    let (a, z) = ((Pt::mm(5.0, 28.0), Pt::mm(12.0, 28.0)), Pt::mm(12.0, 24.0));
    let track = |layer, seg| Track {
        net: Some(NetName("in".into())),
        layer,
        width: Nm(200_000),
        seg,
        locked: false,
    };
    let arc = Seg::Arc {
        a: a.1,
        mid: Pt::mm(14.0, 26.0),
        b: z,
    };
    b.tracks
        .insert(TrackId(1), track(F_CU, Seg::Line { a: a.0, b: a.1 }));
    b.tracks.insert(TrackId(2), track(B_CU, arc));
    // The same net somewhere else, joined to nothing.
    let far = Seg::Line {
        a: Pt::mm(30.0, 2.0),
        b: Pt::mm(35.0, 2.0),
    };
    b.tracks.insert(TrackId(3), track(F_CU, far));
    let via = Via {
        net: Some(NetName("in".into())),
        at: a.1,
        size: Nm(800_000),
        drill: Nm(400_000),
        from: F_CU,
        to: B_CU,
        locked: false,
        finish: Default::default(),
    };
    b.vias.insert(ViaId(1), via);
    s = Session::new(p);
    let first = json!([Item::Track(TrackId(1))]);
    let r = ok(&mut s, "route.connected", json!({"items": first}));
    let all = json!([
        Item::Track(TrackId(1)),
        Item::Track(TrackId(2)),
        Item::Via(ViaId(1))
    ]);
    assert_eq!(r["items"], all);
    assert_eq!(s.undo_depth(), 0);
    ok(
        &mut s,
        "route.set",
        json!({"items": all, "width": 300_000, "drill": 500_000, "net": "out"}),
    );
    let b = board(&s);
    let arc = &b.tracks[&TrackId(2)];
    assert!(arc.width.0 == 300_000 && matches!(arc.seg, Seg::Arc { .. }));
    assert_eq!(b.tracks[&TrackId(3)].width.0, 200_000);
    assert_eq!(b.vias[&ViaId(1)].drill.0, 500_000);
    // The track leaves the layer it was connected on: said, not silent.
    let r = ok(
        &mut s,
        "route.set",
        json!({"items": [Item::Track(TrackId(2))], "layer": 0}),
    );
    assert!(r["clashes"].is_array());
    for (q, field) in [
        (json!({"items": first, "size": 900_000}), "size"),
        (json!({"items": first, "layer": 37}), "layer"),
        (json!({"items": first, "net": "nope"}), "net"),
        (
            json!({"items": [Item::Via(ViaId(1))], "drill": 900_000}),
            "size",
        ),
        (json!({"items": [Item::Via(ViaId(1))], "from": 31}), "to"),
        (json!({"items": [{"Footprint": R1}], "net": "in"}), "items"),
    ] {
        no(&mut s, "route.set", q, field);
    }
}
#[test]
fn a_connection_ends_at_its_pads() {
    let mut s = routed();
    let id = *board(&s).tracks.keys().next().unwrap();
    let net = board(&s).tracks[&id].net.clone();
    let one = json!([Item::Track(id)]);
    let count = |s: &mut Session, through: bool| {
        let r = ok(
            s,
            "route.connected",
            json!({"items": one, "through_pads": through}),
        );
        r["items"].as_array().unwrap().len()
    };
    let own = board(&s).tracks.values().filter(|t| t.net == net).count()
        + board(&s).vias.values().filter(|v| v.net == net).count();
    // The net is routed, so everything on it is connected.
    assert_eq!(count(&mut s, true), own);
    assert!((1..=own).contains(&count(&mut s, false)));
}
