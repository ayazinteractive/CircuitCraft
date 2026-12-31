//! Pairs that change layer, nets with a length range, ball grids, parts of a board and finished routing.
use super::*;

/// The board as an SVG drawing, for eyes: set `CC_ROUTE_SVG` to a directory.
fn draw(name: &str, p: &Project) {
    use std::fmt::Write;
    let Some(dir) = std::env::var_os("CC_ROUTE_SVG") else {
        return;
    };
    let b = p.board.as_ref().unwrap();
    let cu: Vec<LayerId> = b.layers.iter().map(|l| l.id).collect();
    let (lo, hi) = outline_edges(b).iter().fold(
        ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)),
        |(l, h), (a, _)| {
            let (x, y) = (a.x.to_mm(), a.y.to_mm());
            ((l.0.min(x), l.1.min(y)), (h.0.max(x), h.1.max(y)))
        },
    );
    let mut out = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='1600' height='1600' viewBox='{} {} {} {}'><rect x='{0}' y='{1}' width='100%' height='100%' fill='#111'/>",
        lo.0,
        lo.1,
        hi.0 - lo.0,
        hi.1 - lo.1
    );
    let color = ["#e05050", "#c0a030", "#40b060", "#5080f0"];
    for s in board_shapes(b, &cu).iter().rev() {
        let last = s.layers.last().copied().unwrap_or(0);
        let c = match (s.kind, s.layers.len()) {
            (Kind::Hole, _) => "#000",
            (_, 1) if last + 1 == cu.len() => color[3],
            (_, 1) => color[last.min(2)],
            _ => "#bbb",
        };
        let at: Vec<String> = (s.pts.iter())
            .map(|p| format!("{:.4},{:.4}", p.x.to_mm(), p.y.to_mm()))
            .collect();
        let at = if at.len() == 1 {
            format!("{0} {0}", at[0])
        } else {
            at.join(" ")
        };
        let (tag, fill) = if s.pts.len() > 2 {
            ("polygon", c)
        } else {
            ("polyline", "none")
        };
        write!(out, "<{tag} points='{at}' fill='{fill}' stroke='{c}' stroke-width='{:.4}' stroke-linecap='round' stroke-linejoin='round' opacity='.8'/>", 2. * s.r / 1e6).unwrap();
    }
    std::fs::write(
        std::path::Path::new(&dir).join(format!("{name}.svg")),
        out + "</svg>",
    )
    .unwrap();
}
fn show(name: &str, p: &Project) -> (Score, RouteResult) {
    let r = tests::run(p);
    draw(name, &tests::apply(p, &r).0);
    (measure(name, p), r)
}
#[test]
#[ignore = "slow without --release"]
fn bench_more() {
    let usb = [("UDP", "UDM"), ("DP", "DM")];
    for (name, p) in boards::boards().map(|(n, p)| (n, filled(p))) {
        show(name, &p);
    }
    for (name, cu) in [("mcu2 pairs", &[F_CU, B_CU][..]), ("mcu4 pairs", FOUR)] {
        let (s, r) = show(name, &with_pairs(mcu(cu), &usb, 0.2));
        assert_eq!((s.failed, s.new, r.messages), (0, vec![], vec![]), "{name}");
    }
}
#[test]
#[ignore = "slow without --release"]
fn bench_balls() {
    for (name, p) in [
        ("bga256 .8", balls(16, 0.8, 0.4, 4, FOUR, fine())),
        ("bga100 .65", balls(10, 0.65, 0.3, 3, FOUR, fine())),
    ] {
        let (s, _) = show(name, &p);
        assert_eq!((s.failed, s.new), (0, vec![]), "{name}");
    }
}

/// The pair of `usb` with its first end on the back.
fn both_sides() -> Project {
    let mut p = usb(0.2, None);
    let b = p.board.as_mut().unwrap();
    let f = b.footprints.values_mut().next().unwrap();
    f.back = true;
    p
}
#[test]
fn a_pair_changes_layer_with_two_vias_side_by_side() {
    let p = both_sides();
    let (s, r) = show("pair, two sides", &p);
    assert_eq!((s.failed, s.new), (0, vec![]));
    assert_eq!(r.messages, Vec::<String>::new());
    let at = |n: &str| -> Vec<Pt> {
        let own = r.vias.iter().filter(|v| v.net == Some(net(n)));
        own.map(|v| v.at).collect()
    };
    let (a, b) = (at("D_P"), at("D_N"));
    assert!(!a.is_empty() && a.len() == b.len(), "{a:?} {b:?}");
    let apart = dist(a[0], b[0]) / 1e6;
    assert!((1.0..1.01).contains(&apart), "{apart}");
}
/// A wall on the front between the controller and the parts.
#[test]
fn a_pair_dives_under_a_wall() {
    let mut p = usb(0.2, None);
    let b = p.board.as_mut().unwrap();
    let zone = Zone {
        net: None,
        layers: vec![F_CU],
        outline: rect(28., 0., 1., 30.),
        priority: 0,
        keepout: true,
        fill: Default::default(),
        filled_at: None,
    };
    b.zones.insert(ZoneId(9), zone);
    let (s, r) = show("pair, wall", &p);
    assert_eq!((s.failed, s.new), (0, vec![]));
    assert_eq!(r.messages, Vec::<String>::new());
    let of = |n: &str| r.vias.iter().filter(|v| v.net == Some(net(n))).count();
    assert_eq!((of("DP"), of("DM")), (2, 2));
}

/// Two parts with a bus of eight nets between them, `dy` apart so that the tracks differ in length.
fn bus(range: (f64, f64)) -> Project {
    let mut b = Bench::new(60., 50., &[F_CU, B_CU], Limits::default());
    let names: Vec<String> = (0..8).map(|i| format!("DQ{i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let row = |step: f64| -> Vec<Land> {
        (0..8)
            .map(|i| (format!("{}", i + 1), 0., i as f64 * step, 1.2, 0.5, None))
            .collect()
    };
    b.put(&row(1.), (10., 20.), 0, &names);
    b.put(&row(4.), (50., 10.), 0, &names);
    let class = NetClass {
        soft_width: false,
        soft_via: false,
        vias: Default::default(),
        name: "bytes".into(),
        nets: names.iter().map(|n| net(n)).collect(),
        limits: Limits {
            length: Some((Nm::mm(range.0), Nm::mm(range.1))),
            ..Default::default()
        },
    };
    b.p.classes.insert(ClassId(1), class);
    b.p
}
#[test]
fn a_byte_lane_is_tuned_into_its_range() {
    let p = bus((52., 52.5));
    let (s, r) = show("byte lane", &p);
    assert_eq!((s.failed, s.new), (0, vec![]));
    assert_eq!(r.messages, Vec::<String>::new());
    let again = tests::run(&p);
    assert_eq!((&r.tracks, &r.vias), (&again.tracks, &again.vias));
}
#[test]
fn a_length_out_of_reach_is_reported_with_numbers() {
    let r = tests::run(&bus((20., 41.)));
    assert!(r.failed.is_empty());
    let long = r.messages.iter().filter(|m| m.contains("mm too long"));
    assert!(long.count() > 3, "{:?}", r.messages);
    let r = tests::run(&bus((900., 901.)));
    let m = r.messages.iter().find(|m| m.contains("mm too short"));
    assert!(
        m.is_some_and(|m| m.contains("can reach about")),
        "{:?}",
        r.messages
    );
}
#[test]
fn only_the_pads_in_the_area_are_joined() {
    let p = bga();
    let q = RouteRequest {
        area: rect(0., 0., 32., 50.),
        ..Default::default()
    };
    let r = autoroute(&p, &q, &mut |_| {}, &Cancel::default());
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    let (half, new) = tests::apply(&p, &r);
    assert_eq!(new, vec![]);
    // S30 goes to the right edge.
    let on = |r: &RouteResult, n: &str| r.tracks.iter().any(|t| t.net == Some(net(n)));
    assert!(on(&r, "S2") && !on(&r, "S30"));
    // The rest later: what is there stays, and the board gets finished.
    let r = tests::run(&half);
    assert!(on(&r, "S30") && !on(&r, "S2"));
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    assert_eq!(r.removed, Default::default());
}
#[test]
fn a_via_stands_in_a_pad_only_when_allowed() {
    let p = balls(8, 0.65, 0.4, 1, FOUR, fine());
    let on = |allow: bool| {
        let q = RouteRequest {
            via_in_pad: allow,
            ..Default::default()
        };
        let r = autoroute(&p, &q, &mut |_| {}, &Cancel::default());
        assert_eq!(tests::apply(&p, &r).1, vec![]);
        let pads = board_shapes(p.board.as_ref().unwrap(), FOUR);
        let inside = |v: &&Via| pads.iter().any(|s| s.pad && s.dist_seg(v.at, v.at) == 0.);
        let marked = r
            .vias
            .iter()
            .filter(|v| v.finish.hole == Some(Hole::Capped))
            .count();
        assert_eq!(r.vias.iter().filter(inside).count(), marked);
        (marked, r.open.len())
    };
    assert_eq!(on(false).0, 0);
    let (vias, open) = on(true);
    assert!(vias > 0 && open == 0, "{vias} {open}");
}
/// Length of the tracks in mm and number of vias.
fn size(p: &Project) -> (f64, usize) {
    let b = p.board.as_ref().unwrap();
    let len = b
        .tracks
        .values()
        .map(|t| interactive::length(&t.seg))
        .sum::<f64>();
    (len / 1e6, b.vias.len())
}
fn improved(p: &Project) -> (Project, RouteResult) {
    let q = RouteRequest {
        improve: true,
        ..Default::default()
    };
    let r = autoroute(p, &q, &mut |_| {}, &Cancel::default());
    let mut bare = p.clone();
    let b = bare.board.as_mut().unwrap();
    b.tracks.retain(|k, _| !r.removed.0.contains(k));
    b.vias.retain(|k, _| !r.removed.1.contains(k));
    let after = tests::apply(&bare, &r).0;
    let codes = |p: &Project| Drc::new(p).check(&Cancel::default()).len();
    assert!(codes(&after) <= codes(p));
    (after, r)
}
#[test]
fn finished_routing_gets_better_and_never_worse() {
    let p = tests::dense();
    let quick = RouteRequest {
        max_passes: 1,
        ..Default::default()
    };
    let r = autoroute(&p, &quick, &mut |_| {}, &Cancel::default());
    let old = tests::apply(&p, &r).0;
    let (new, r) = improved(&old);
    println!("{:?} -> {:?} {:?}", size(&old), size(&new), r.messages);
    assert!(size(&new).1 <= size(&old).1);
    let (again, _) = improved(&new);
    assert!(size(&again).1 <= size(&new).1);
}
#[test]
fn a_detour_by_hand_is_straightened() {
    let mut b = Bench::new(40., 20., &[F_CU, B_CU], Limits::default());
    b.chip((4., 5.), 0, "", "A");
    b.chip((36., 5.), 0, "A", "");
    let pads = board_shapes(b.p.board.as_ref().unwrap(), &[F_CU]);
    let ends: Vec<Pt> = pads
        .iter()
        .filter(|s| s.net == Some(net("A")))
        .map(|s| s.anchors[0])
        .collect();
    let way = [
        ends[0],
        Pt::mm(10., 11.),
        Pt::mm(20., 16.),
        Pt::mm(30., 13.),
        ends[1],
    ];
    let board = b.p.board.as_mut().unwrap();
    for (k, w) in way.windows(2).enumerate() {
        let t = Track {
            net: Some(net("A")),
            layer: F_CU,
            width: Nm(250_000),
            seg: Seg::Line { a: w[0], b: w[1] },
            locked: false,
        };
        board.tracks.insert(TrackId(k as u128 + 1), t);
    }
    let (new, r) = improved(&b.p);
    assert_eq!((r.removed.0.len(), askew(&r)), (4, 0));
    assert!(size(&new).0 < size(&b.p).0 - 5., "{:?}", size(&new));
}
#[test]
#[ignore = "slow without --release"]
fn cancel_is_quick_everywhere() {
    let done = tests::apply(&mcu(FOUR), &tests::run(&mcu(FOUR))).0;
    let boards = [
        (balls(16, 0.8, 0.4, 4, FOUR, fine()), false),
        (both_sides(), false),
        (bus((900., 901.)), false),
        (
            with_pairs(mcu(&[F_CU, B_CU]), &[("UDP", "UDM"), ("DP", "DM")], 0.2),
            false,
        ),
        (done, true),
        (tight_usb(), false),
    ];
    let mut worst = 0.0f64;
    for (k, (p, improve)) in boards.iter().enumerate() {
        for ms in [1, 30, 60, 100, 150, 250, 400, 700, 1100, 1600, 2300, 3200] {
            let c = Cancel::default();
            let (d, q) = (
                c.clone(),
                RouteRequest {
                    improve: *improve,
                    ..Default::default()
                },
            );
            let timer = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                d.cancel();
                Instant::now()
            });
            let r = autoroute(p, &q, &mut |_| {}, &c);
            let end = Instant::now();
            let at = timer.join().unwrap();
            if end > at {
                assert!(r.tracks.is_empty(), "{k} {ms}");
                let wait = (end - at).as_secs_f64() * 1e3;
                if wait > worst {
                    println!("board {k}, {ms} ms: {wait:.1}");
                }
                worst = worst.max(wait);
            }
        }
    }
    assert!(worst < 50., "{worst}");
}
#[test]
#[ignore = "slow without --release"]
fn a_pair_in_the_way_is_laid_again_beside_the_net() {
    let p = with_pairs(mcu(&[F_CU, B_CU]), &[("UDP", "UDM"), ("DP", "DM")], 0.2);
    let (q, c) = (RouteRequest::default(), Cancel::default());
    let mut first = attempt(&p, &q, &Plan::default(), &mut |_| {}, &c);
    first.open = vec![OpenPin {
        net: net("IO26"),
        pin: "X1.40".into(),
        why: String::new(),
    }];
    let r = around_pairs(&p, &q, first, &c);
    assert_eq!((r.open, r.pairs), (vec![], 2));
    assert_eq!(r.messages, Vec::<String>::new());
}
#[test]
fn a_pair_reaches_fine_pitch_pads_and_resistors_with_single_ends() {
    let (s, r) = show("tight usb", &tight_usb());
    assert_eq!(
        (s.failed, s.new, r.pairs),
        (0, vec![], 2),
        "{:?}",
        r.messages
    );
    assert!(
        r.messages
            .iter()
            .all(|m| m.contains("run as single tracks")),
        "{:?}",
        r.messages
    );
}
/// The rows of a USB-C receptacle: both nets twice, in turn.
#[test]
fn doubled_connector_pads_are_joined_at_the_end() {
    let mut b = Bench::new(40., 30., &[F_CU, B_CU], Limits::default());
    b.class(&["DP", "DM"], (0.15, 0.2, 1.));
    let row = |n: usize| -> Vec<Land> {
        (0..n)
            .map(|i| (format!("{}", i + 1), 0., i as f64 * 0.5, 1.2, 0.3, None))
            .collect()
    };
    b.put(
        &row(8),
        (5., 13.),
        0,
        &["VBUS", "CC", "DM", "DP", "DM", "DP", "SBU", "VBUS"],
    );
    b.put(
        &row(6),
        (33., 18.),
        0,
        &["A", "GND", "DP", "DM", "CC", "SBU"],
    );
    b.header((20., 4.), 4, &["VBUS", "A", "GND", "SBU"]);
    let p = with_pairs(b.p, &[("DP", "DM")], 0.2);
    let (s, r) = show("usb c", &p);
    assert_eq!(
        (s.failed, s.new, r.pairs),
        (0, vec![], 1),
        "{:?}",
        r.messages
    );
}

#[test]
fn a_track_in_the_way_moves_only_when_asked() {
    let p = in_the_way();
    let run = |rip: bool| {
        let q = RouteRequest {
            rip,
            ..Default::default()
        };
        autoroute(&p, &q, &mut |_| {}, &Cancel::default())
    };
    let r = run(false);
    assert_eq!((r.failed.len(), r.removed.0.len()), (1, 0), "{:?}", r.open);
    let r = run(true);
    assert_eq!((r.failed.len(), r.removed.0.len()), (0, 3), "{:?}", r.open);
}
