use super::geometry::*;
use super::*;
use cc_geom::dist;
use egui::Rect;
fn board(back: bool) -> Board {
    let pad = Pad {
        margin: Default::default(),
        number: "1".into(),
        at: Pt::mm(2.0, 0.0),
        rot: Angle(0),
        size: Pt::mm(1.0, 0.5),
        shape: PadShape::Rect,
        drill: None,
        layers: vec![F_CU],
    };
    let f = Placed {
        symbol: None,
        designator: "R1".into(),
        footprint: Footprint {
            pads: vec![pad],
            ..Default::default()
        },
        at: Pt::mm(10.0, 10.0),
        rot: Angle(0),
        back,
        locked: false,
        nets: [("1".to_string(), NetName("A".into()))].into(),
        not_fitted: false,
        value: String::new(),
    };
    let t = Track {
        net: None,
        layer: F_CU,
        width: Nm::mm(0.2),
        seg: Seg::Line {
            a: Pt::mm(0.0, 0.0),
            b: Pt::mm(5.0, 0.0),
        },
        locked: false,
    };
    Board {
        footprints: [(FootprintId(1), f)].into(),
        tracks: [(TrackId(2), t)].into(),
        ..Default::default()
    }
}
#[test]
fn path_is_45_then_straight() {
    let v = path45(Pt::new(0, 0), Pt::new(10, -3), false);
    assert_eq!(v, [Pt::new(0, 0), Pt::new(3, -3), Pt::new(10, -3)]);
    assert_eq!(path45(Pt::new(0, 0), Pt::new(0, 5), false).len(), 2);
    assert_eq!(path45(Pt::new(1, 1), Pt::new(1, 1), true).len(), 1);
}
#[test]
fn back_pad_is_mirrored_and_on_b_cu() {
    let net = |b: &Board, x, l| copper_at(b, Pt::mm(x, 10.0), l, 0.0).and_then(|h| h.1);
    let a = Some(NetName("A".into()));
    assert_eq!(net(&board(false), 12.0, F_CU), a);
    assert_eq!(net(&board(true), 8.0, B_CU), a);
    assert_eq!(net(&board(true), 8.0, F_CU), None);
    assert_eq!(net(&board(true), 12.0, B_CU), None);
}
#[test]
fn hits_and_hidden_layers() {
    let (b, none) = (board(false), BTreeSet::new());
    let at = |x, y, h: &BTreeSet<_>| hit(&b, Pt::mm(x, y), 0.0, &hiding(h));
    assert_eq!(at(12.0, 10.0, &none), Some(Item::Footprint(FootprintId(1))));
    assert_eq!(at(2.0, 0.05, &none), Some(Item::Track(TrackId(2))));
    assert_eq!(at(2.0, 0.05, &[F_CU].into()), None);
    assert_eq!(at(30.0, 30.0, &none), None);
}
#[test]
fn arc_passes_through_mid() {
    for y in [1.0, -1.0] {
        let (a, mid, b) = (Pt::mm(-1.0, 0.0), Pt::mm(0.0, y), Pt::mm(1.0, 0.0));
        let v = seg_pts(&Seg::Arc { a, mid, b });
        assert!(dist(v[12], mid) < 10.0, "{:?}", v[12]);
    }
}
fn hiding(h: &BTreeSet<LayerId>) -> State {
    State {
        hidden: h.clone(),
        ..Default::default()
    }
}
fn frame(ctx: &egui::Context, p: &Project, s: &mut State, ev: Vec<egui::Event>) -> Vec<Event> {
    let mut out = Vec::new();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
        events: ev,
        ..Default::default()
    };
    let mut full = ctx.run_ui(input, |ui| out.extend(show(ui, p, s)));
    full.textures_delta.clear();
    out
}
#[test]
fn zone_outline_is_hit_but_not_its_inside() {
    let mut b = board(false);
    let c = |x, y| Pt::mm(x, y);
    let zone = Zone {
        net: None,
        layers: vec![B_CU],
        outline: vec![c(20., 0.), c(40., 0.), c(40., 20.), c(20., 20.)],
        priority: 0,
        keepout: false,
        fill: Default::default(),
        filled_at: None,
    };
    b.zones.insert(ZoneId(9), zone);
    let at = |x, y, h: &BTreeSet<_>| hit(&b, Pt::mm(x, y), 50_000.0, &hiding(h));
    // The closing edge counts too.
    assert_eq!(at(20.0, 10.0, &[].into()), Some(Item::Zone(ZoneId(9))));
    assert_eq!(at(30.0, 10.0, &[].into()), None);
    assert_eq!(at(20.0, 10.0, &[B_CU].into()), None);
    assert!(locate(&b, &Item::Zone(ZoneId(9))).is_some());
    assert_eq!(
        locate(&b, &Item::Net(NetName("A".into()))),
        Some(c(12., 10.))
    );
}
#[test]
fn text_turns_with_its_part_and_stays_readable() {
    let mut f = board(false).footprints[&FootprintId(1)].clone();
    f.rot = Angle(90_000);
    assert_eq!(text_rot(&f, Angle(0)), 90_000);
    assert_eq!(text_rot(&f, Angle(90_000)), 0);
    f.back = true;
    assert_eq!(text_rot(&f, Angle(45_000)), 45_000);
}
/// Text is stroked, so its lines tell where it reads from.
#[test]
fn text_on_the_back_is_mirrored() {
    let first_stroke = |layer| {
        let mut b = board(false);
        b.footprints.clear();
        b.tracks.clear();
        let kind = DrawingKind::Text {
            at: Pt::mm(5.0, 5.0),
            text: "L".into(),
            height: Nm::mm(5.0),
            rot: Angle(0),
        };
        let text = Drawing {
            layer,
            width: Nm(0),
            kind,
        };
        b.drawings.insert(ShapeId(1), text);
        let p = Project {
            board: Some(b),
            ..Default::default()
        };
        let (ctx, mut s) = (egui::Context::default(), State::default());
        s.fitted = true;
        s.hide_grid = true;
        s.view.center = (5e6, 5e6);
        let mut out = ctx.run_ui(Default::default(), |ui| drop(show(ui, &p, &mut s)));
        out.textures_delta.clear();
        let mut lines = out.shapes.iter().filter_map(|c| match &c.shape {
            egui::Shape::LineSegment { points, .. } => Some(*points),
            _ => None,
        });
        // The stem of the L, then its foot.
        let (_, foot) = (lines.next().unwrap(), lines.next().unwrap());
        foot[1].x - foot[0].x
    };
    assert!(first_stroke(F_SILK) > 0.0);
    assert!(first_stroke(B_SILK) < 0.0);
}
fn button(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}
#[test]
fn drag_moves_once_and_track_ends_on_same_net() {
    let mut b = board(false);
    let mut f = b.footprints[&FootprintId(1)].clone();
    f.at = Pt::mm(10.0, 16.0);
    b.footprints.insert(FootprintId(3), f);
    let p = Project {
        board: Some(b),
        ..Default::default()
    };
    let (ctx, mut s) = (egui::Context::default(), State::default());
    for _ in 0..2 {
        frame(&ctx, &p, &mut s, vec![]);
    }
    assert!(s.fitted);
    let r = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
    // The Ui margin is symmetric, so the center is the same.
    let (a, z) = (
        s.view.to_screen(r, Pt::mm(12.0, 10.0)),
        s.view.to_screen(r, Pt::mm(12.0, 16.0)),
    );
    let to = a + egui::vec2(60.0, 0.0);
    let mut got = Vec::new();
    for ev in [
        vec![egui::Event::PointerMoved(a)],
        vec![button(a, true)],
        vec![egui::Event::PointerMoved(to)],
        vec![button(to, false)],
        vec![],
    ] {
        got.extend(frame(&ctx, &p, &mut s, ev));
    }
    let n = got
        .iter()
        .filter(|e| matches!(e, Event::Moved { .. }))
        .count();
    assert_eq!(n, 1, "{got:?}");
    s.tool = "track".into();
    got.clear();
    for q in [a, z] {
        for ev in [
            vec![egui::Event::PointerMoved(q)],
            vec![button(q, true)],
            vec![button(q, false)],
        ] {
            got.extend(frame(&ctx, &p, &mut s, ev));
        }
    }
    assert_eq!(
        got,
        [Event::TrackDone {
            layer: F_CU,
            net: Some(NetName("A".into())),
            path: vec![Pt::mm(12.0, 10.0), Pt::mm(12.0, 16.0)],
        }]
    );
}
#[test]
fn pair_picks_two_nets_then_draws_the_centre_line() {
    let mut b = board(false);
    let mut f = b.footprints[&FootprintId(1)].clone();
    f.at = Pt::mm(10.0, 16.0);
    f.nets.insert("1".into(), NetName("B".into()));
    b.footprints.insert(FootprintId(3), f);
    let p = Project {
        board: Some(b),
        ..Default::default()
    };
    let (ctx, mut s) = (egui::Context::default(), State::default());
    frame(&ctx, &p, &mut s, vec![]);
    s.tool = "pair".into();
    let r = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
    let mut got = Vec::new();
    let line = [Pt::mm(12.0, 13.0), Pt::mm(6.0, 13.0)];
    for (at, clicks) in [
        (Pt::mm(12.0, 10.0), 1),
        (Pt::mm(12.0, 16.0), 1),
        (line[0], 1),
        (line[1], 2),
    ] {
        let q = s.view.to_screen(r, at);
        // Long enough that clicks on different points do not count as one double click.
        for _ in 0..30 {
            got.extend(frame(&ctx, &p, &mut s, vec![egui::Event::PointerMoved(q)]));
        }
        for _ in 0..clicks {
            got.extend(frame(&ctx, &p, &mut s, vec![button(q, true)]));
            got.extend(frame(&ctx, &p, &mut s, vec![button(q, false)]));
        }
    }
    let [Event::PairDone { a, b, layer, path }] = got.as_slice() else {
        panic!("{got:?}");
    };
    assert_eq!((a.0.as_str(), b.0.as_str(), *layer), ("A", "B", F_CU));
    assert_eq!(path, &line);
}
/// Run with `--release -- --ignored --nocapture`; prints ms per frame, tessellation included.
#[test]
#[ignore = "timing"]
fn frame_time_with_20000_tracks() {
    let p = big();
    let (ctx, mut s) = (egui::Context::default(), State::default());
    for (name, zoom) in [("whole board", 1.0), ("zoom 4", 4.0), ("zoom 20", 20.0)] {
        s.fitted = false;
        s.rats = Some(Rats::default());
        let run = |s: &mut State| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1440.0, 900.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| drop(show(ui, &p, s)));
            out.textures_delta.clear();
            ctx.tessellate(out.shapes, out.pixels_per_point).len()
        };
        run(&mut s);
        s.view.scale *= zoom;
        run(&mut s);
        let t = std::time::Instant::now();
        for _ in 0..50 {
            run(&mut s);
        }
        println!("{name}: {:.2} ms", t.elapsed().as_secs_f64() * 20.0);
    }
}
/// 20,000 track segments on two layers and 500 footprints of 8 pads.
fn big() -> Project {
    let mut b = board(false);
    let mut part = b.footprints[&FootprintId(1)].clone();
    let pad = part.footprint.pads[0].clone();
    part.footprint.pads = (0..8)
        .map(|i| Pad {
            number: i.to_string(),
            at: Pt::mm(f64::from(i % 4), f64::from(i / 4) * 3.0),
            ..pad.clone()
        })
        .collect();
    for i in 0..500_u32 {
        part.at = Pt::mm(f64::from(i % 25) * 8.0, f64::from(i / 25) * 10.0);
        b.footprints
            .insert(FootprintId(u128::from(i)), part.clone());
    }
    for i in 0..20_000_u32 {
        let a = Pt::mm(f64::from(i % 200), f64::from(i / 200) * 2.0);
        let t = Track {
            net: Some(NetName(format!("N{}", i / 20))),
            layer: if i % 2 == 0 { F_CU } else { B_CU },
            width: Nm::mm(0.2),
            seg: Seg::Line {
                a,
                b: a + Pt::mm(0.9, 0.5),
            },
            locked: false,
        };
        b.tracks.insert(TrackId(u128::from(i)), t);
    }
    Project {
        board: Some(b),
        ..Default::default()
    }
}
const SCREEN: Rect = Rect {
    min: Pos2::ZERO,
    max: egui::pos2(800.0, 600.0),
};
/// Presses at the first point, moves through the others and lets go at the last.
fn drag(ctx: &egui::Context, p: &Project, s: &mut State, by: &[Pos2]) -> Vec<Event> {
    let mut got = frame(ctx, p, s, vec![egui::Event::PointerMoved(by[0])]);
    got.extend(frame(ctx, p, s, vec![button(by[0], true)]));
    for q in &by[1..] {
        got.extend(frame(ctx, p, s, vec![egui::Event::PointerMoved(*q)]));
    }
    got.extend(frame(ctx, p, s, vec![button(by[by.len() - 1], false)]));
    got.extend(frame(ctx, p, s, vec![]));
    got
}
fn click(ctx: &egui::Context, p: &Project, s: &mut State, at: Pt) -> Vec<Event> {
    let q = s.view.to_screen(SCREEN, at);
    let mut got = Vec::new();
    // Long enough that clicks on different points do not count as one double click.
    for _ in 0..30 {
        got.extend(frame(ctx, p, s, vec![egui::Event::PointerMoved(q)]));
    }
    got.extend(frame(ctx, p, s, vec![button(q, true)]));
    got.extend(frame(ctx, p, s, vec![button(q, false)]));
    got
}
fn key(key: egui::Key) -> Vec<egui::Event> {
    vec![egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    }]
}
fn ready(b: Board) -> (egui::Context, Project, State) {
    let p = Project {
        board: Some(b),
        ..Default::default()
    };
    let (ctx, mut s) = (egui::Context::default(), State::default());
    for _ in 0..2 {
        frame(&ctx, &p, &mut s, vec![]);
    }
    (ctx, p, s)
}
#[test]
fn band_takes_the_inside_or_all_it_touches() {
    let (ctx, p, mut s) = ready(board(false));
    // The part is inside the box, the track (0..5 mm) only crosses it.
    let a = s.view.to_screen(SCREEN, Pt::mm(3.0, -1.0));
    let z = s.view.to_screen(SCREEN, Pt::mm(14.0, 12.0));
    drag(&ctx, &p, &mut s, &[a, z]);
    assert_eq!(s.selected, [Item::Footprint(FootprintId(1))]);
    drag(&ctx, &p, &mut s, &[z, a]);
    let both = [Item::Footprint(FootprintId(1)), Item::Track(TrackId(2))];
    assert_eq!(s.selected, both);
    s.skip.insert(Kind::Track);
    assert_eq!(
        items_in(p.board.as_ref().unwrap(), &s, None, false).len(),
        1
    );
}
#[test]
fn a_group_moves_together_without_locked_items() {
    let mut b = board(false);
    let mut fixed = b.tracks[&TrackId(2)].clone();
    fixed.locked = true;
    b.tracks.insert(TrackId(7), fixed);
    let (ctx, p, mut s) = ready(b);
    s.selected = vec![
        Item::Footprint(FootprintId(1)),
        Item::Track(TrackId(2)),
        Item::Track(TrackId(7)),
    ];
    let a = s.view.to_screen(SCREEN, Pt::mm(12.0, 10.0));
    let z = s.view.to_screen(SCREEN, Pt::mm(14.0, 11.0));
    let got = drag(&ctx, &p, &mut s, &[a, z]);
    let items = s.selected[..2].to_vec();
    let by = Pt::mm(2.0, 1.0);
    assert_eq!(got, [Event::MovedItems { items, by }]);
}
#[test]
fn an_area_closes_on_its_first_corner() {
    let (ctx, p, mut s) = ready(board(false));
    s.tool = "zone".into();
    let ring = [Pt::mm(1.0, 2.0), Pt::mm(9.0, 2.0), Pt::mm(9.0, 8.0)];
    for q in ring {
        assert_eq!(click(&ctx, &p, &mut s, q), []);
    }
    click(&ctx, &p, &mut s, Pt::mm(3.0, 8.0));
    frame(&ctx, &p, &mut s, key(egui::Key::Backspace));
    assert_eq!(s.draft, ring, "Backspace removes the last corner");
    let got = click(&ctx, &p, &mut s, ring[0]);
    assert_eq!(got, [Event::Area(ring.to_vec())]);
    assert!(s.draft.is_empty());
}
#[test]
fn measures_copper_to_copper() {
    let (b, s) = (board(false), State::default());
    // The pad reaches from 11.5 to 12.5 mm, the track is 0.2 mm wide and ends at 5 mm.
    let d = gap(&b, Pt::mm(12.0, 10.0), Pt::mm(4.0, 0.0), &s).unwrap();
    let want = (6.5e6_f64).hypot(9.75e6) - 1e5;
    assert!((d - want).abs() < 2.0, "{d} {want}");
    assert_eq!(gap(&b, Pt::mm(12.0, 10.0), Pt::mm(30.0, 0.0), &s), None);
    let arc = Seg::Arc {
        a: Pt::mm(-1.0, 0.0),
        mid: Pt::mm(0.0, 1.0),
        b: Pt::mm(1.0, 0.0),
    };
    assert!((seg_length(&arc) - std::f64::consts::PI * 1e6).abs() < 2.0);
}
#[test]
fn single_layer_mode_leaves_other_copper_alone() {
    let (b, mut s) = (board(false), State::default());
    s.active = B_CU;
    let track = |s: &State| hit(&b, Pt::mm(2.0, 0.0), 0.0, s);
    assert_eq!(track(&s), Some(Item::Track(TrackId(2))));
    s.single = true;
    assert_eq!(track(&s), None);
    assert!(s.shows(F_SILK));
}
#[test]
fn open_connections_end_in_the_middle_of_pads() {
    let mut b = board(false);
    let mut f = b.footprints[&FootprintId(1)].clone();
    f.at = Pt::mm(10.0, 16.0);
    b.footprints.insert(FootprintId(3), f);
    let mut ends: Vec<_> = ratsnest(&b).iter().flat_map(|r| [r.1, r.2]).collect();
    ends.sort_by_key(|q| q.y);
    assert_eq!(ends, [Pt::mm(12.0, 10.0), Pt::mm(12.0, 16.0)]);
}
#[test]
fn open_connections_follow_a_drag() {
    let mut b = board(false);
    let mut f = b.footprints[&FootprintId(1)].clone();
    f.at = Pt::mm(10.0, 16.0);
    b.footprints.insert(FootprintId(3), f);
    let (ctx, p, mut s) = ready(b);
    let (from, to) = (Pt::mm(12.0, 10.0), Pt::mm(15.0, 11.0));
    let [a, z] = [from, to].map(|q| s.view.to_screen(SCREEN, q));
    frame(&ctx, &p, &mut s, vec![egui::Event::PointerMoved(a)]);
    frame(&ctx, &p, &mut s, vec![button(a, true)]);
    let input = egui::RawInput {
        screen_rect: Some(SCREEN),
        events: vec![egui::Event::PointerMoved(z)],
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| drop(show(ui, &p, &mut s)));
    out.textures_delta.clear();
    let other = s.view.to_screen(SCREEN, Pt::mm(12.0, 16.0));
    let joins = |c: &egui::epaint::ClippedShape| match &c.shape {
        egui::Shape::LineSegment { points: [p, q], .. } => {
            let near = |a: &Pos2, b: Pos2| a.distance(b) < 0.5;
            (near(p, z) && near(q, other)) || (near(q, z) && near(p, other))
        }
        _ => false,
    };
    assert!(out.shapes.iter().any(joins));
}
