use super::*;
use cc_geom::dist_seg_seg;
use cc_net::ratsnest;

const MM: i64 = 1_000_000;
fn net(s: &str) -> NetName {
    NetName(s.into())
}
fn pt(x: f64, y: f64) -> Pt {
    Pt::mm(x, y)
}
/// 40 x 30 mm board with two copper layers.
fn board() -> Project {
    let layer = |id| Layer {
        id,
        name: String::new(),
        kind: LayerKind::Copper,
        thickness: Nm(35_000),
        epsilon_r: None,
    };
    let outer = vec![pt(0., 0.), pt(40., 0.), pt(40., 30.), pt(0., 30.)];
    Project {
        board: Some(Board {
            layers: vec![layer(F_CU), layer(B_CU)],
            outline: vec![Drawing {
                layer: EDGE,
                width: Nm(0),
                kind: DrawingKind::Poly(Poly {
                    outer,
                    holes: vec![],
                }),
            }],
            ..Default::default()
        }),
        ..Default::default()
    }
}
fn brd(p: &mut Project) -> &mut Board {
    p.board.as_mut().unwrap()
}
fn pad(p: &mut Project, n: &str, at: Pt, size: f64) {
    let b = brd(p);
    let id = b.footprints.len() as u128 + 1;
    let pad = Pad {
        margin: Default::default(),
        number: "1".into(),
        at: Pt::default(),
        rot: Angle(0),
        size: pt(size, size),
        shape: PadShape::Rect,
        drill: None,
        layers: vec![F_CU],
    };
    let f = Placed {
        symbol: None,
        designator: format!("P{id}"),
        footprint: Footprint {
            pads: vec![pad],
            ..Default::default()
        },
        at,
        rot: Angle(0),
        back: false,
        locked: false,
        nets: [("1".to_string(), net(n))].into(),
        not_fitted: false,
        value: String::new(),
    };
    b.footprints.insert(FootprintId(id), f);
}
fn track(p: &mut Project, n: &str, layer: LayerId, pts: &[Pt]) {
    let like = Track {
        net: Some(net(n)),
        layer,
        width: Nm(250_000),
        seg: Seg::Line {
            a: pts[0],
            b: pts[0],
        },
        locked: false,
    };
    let b = brd(p);
    for t in lines(&like, pts) {
        let id = TrackId(b.tracks.len() as u128 + 1);
        b.tracks.insert(id, t);
    }
}
fn via(p: &mut Project, n: &str, at: Pt) {
    let b = brd(p);
    let id = ViaId(b.vias.len() as u128 + 1);
    let v = Via {
        net: Some(net(n)),
        at,
        size: Nm(800_000),
        drill: Nm(400_000),
        from: F_CU,
        to: B_CU,
        locked: false,
        finish: Default::default(),
    };
    b.vias.insert(id, v);
}
fn applied(p: &Project, e: &Edit) -> Project {
    let mut q = p.clone();
    let b = brd(&mut q);
    for id in &e.remove {
        assert!(b.tracks.remove(id).is_some());
    }
    for (id, at) in &e.move_vias {
        b.vias.get_mut(id).unwrap().at = *at;
    }
    b.tracks
        .extend(e.tracks.iter().map(|t| (TrackId::new(), t.clone())));
    q
}
/// Full rule check, independent of the per-item check the code under test uses.
fn dirt(p: &Project) -> Vec<Finding> {
    let codes = [
        "short",
        "clearance",
        "keepout",
        "edge-clearance",
        "hole-to-hole",
    ];
    let mut f = Drc::new(p).check(&Cancel::default());
    f.retain(|f| codes.contains(&f.code.as_str()));
    f
}
fn rats(p: &Project) -> usize {
    ratsnest(p.board.as_ref().unwrap()).len()
}
/// The result is clean and nothing lost its connection; the pushing net may be new.
fn check(p: &Project, e: &Edit) -> Project {
    assert_eq!(dirt(p), vec![], "the test board itself is dirty");
    let q = applied(p, e);
    assert_eq!(dirt(&q), vec![]);
    assert!(
        rats(&q) <= rats(p),
        "{:?}",
        ratsnest(q.board.as_ref().unwrap())
    );
    q
}
fn go(p: &Project, path: &[Pt]) -> Result<Edit, String> {
    push(p, Some(&net("H")), F_CU, path, Nm(250_000))
}
fn all_45(e: &Edit) -> bool {
    e.tracks.iter().all(|t| {
        let Seg::Line { a, b } = t.seg else {
            return false;
        };
        let (dx, dy) = ((a.x.0 - b.x.0).abs(), (a.y.0 - b.y.0).abs());
        dx.min(dy).min((dx - dy).abs()) <= 4
    })
}

#[test]
fn free_path_returns_only_the_new_tracks() {
    let mut p = board();
    track(&mut p, "A", F_CU, &[pt(5., 20.), pt(30., 20.)]);
    let e = go(&p, &[pt(5., 5.), pt(10., 5.), pt(15., 5.), pt(20., 10.)]).unwrap();
    assert_eq!((e.tracks.len(), e.remove.len()), (2, 0));
    assert!(e.move_vias.is_empty() && e.vias.is_empty());
    check(&p, &e);
    assert!(go(&p, &[pt(5., 5.), pt(5., 5.)]).is_err());
}
#[test]
fn a_row_of_tracks_is_shoved_and_stays_on_its_pads() {
    let mut p = board();
    for (i, n) in ["A", "B", "C"].iter().enumerate() {
        let y = 10.0 + 0.5 * i as f64;
        // Pads far enough apart; the tracks run together in the middle.
        let far = 10.0 + 2.0 * i as f64;
        let x = 5.0 + (far - y);
        pad(&mut p, n, pt(4., far), 1.);
        pad(&mut p, n, pt(36., far), 1.);
        let mid = [pt(x, y), pt(40.0 - x, y)];
        let path = [
            &[pt(4., far), pt(5., far)],
            &mid[..],
            &[pt(35., far), pt(36., far)],
        ]
        .concat();
        track(&mut p, n, F_CU, &path);
    }
    assert_eq!(rats(&p), 0);
    let e = go(&p, &[pt(12., 9.8), pt(28., 9.8)]).unwrap();
    assert!(e.remove.len() >= 3, "{e:?}");
    assert!(all_45(&e), "{e:?}");
    assert_eq!(rats(&check(&p, &e)), 0);
}
#[test]
fn a_via_moves_with_its_tracks_on_both_layers() {
    let mut p = board();
    pad(&mut p, "A", pt(20., 20.), 1.);
    via(&mut p, "A", pt(20., 10.));
    via(&mut p, "A", pt(30., 20.));
    track(&mut p, "A", F_CU, &[pt(20., 20.), pt(20., 10.)]);
    track(&mut p, "A", B_CU, &[pt(20., 10.), pt(30., 20.)]);
    let e = go(&p, &[pt(5., 9.7), pt(35., 9.7)]).unwrap();
    assert_eq!(e.move_vias.len(), 1);
    let q = check(&p, &e);
    assert_eq!(rats(&q), 0);
    let at = e.move_vias[0].1;
    let moved = dist(at, pt(20., 10.));
    assert!(moved < 0.5e6, "moved {moved}");
    // Joined at the exact centre, not just touching.
    for l in [F_CU, B_CU] {
        assert!(
            e.tracks
                .iter()
                .any(|t| t.layer == l && matches!(t.seg, Seg::Line { a, b } if a == at || b == at))
        );
    }
}
#[test]
fn a_branch_halfway_moves_with_the_track() {
    let mut p = board();
    pad(&mut p, "A", pt(4., 10.), 1.);
    pad(&mut p, "A", pt(36., 10.), 1.);
    pad(&mut p, "A", pt(20., 20.), 1.);
    track(&mut p, "A", F_CU, &[pt(4., 10.), pt(36., 10.)]);
    track(&mut p, "A", F_CU, &[pt(20., 10.), pt(20., 20.)]);
    let e = go(&p, &[pt(10., 9.8), pt(30., 9.8)]).unwrap();
    assert_eq!(rats(&check(&p, &e)), 0);
    assert!(all_45(&e), "{e:?}");
}
#[test]
fn an_arc_is_shoved_too() {
    let mut p = board();
    pad(&mut p, "A", pt(10., 10.), 1.);
    pad(&mut p, "A", pt(30., 10.), 1.);
    track(&mut p, "A", F_CU, &[pt(10., 10.), pt(30., 10.)]);
    brd(&mut p).tracks.values_mut().for_each(|t| {
        t.seg = Seg::Arc {
            a: pt(10., 10.),
            mid: pt(20., 14.),
            b: pt(30., 10.),
        }
    });
    let e = go(&p, &[pt(20., 3.), pt(20., 13.8)]).unwrap();
    assert_eq!(rats(&check(&p, &e)), 0);
}
#[test]
fn what_cannot_move_blocks_and_is_named() {
    let base = || {
        let mut p = board();
        track(&mut p, "A", F_CU, &[pt(5., 10.), pt(35., 10.)]);
        p
    };
    let path = [pt(10., 9.8), pt(30., 9.8)];
    assert!(go(&base(), &path).is_ok());
    let fails = |p: &Project, want: &str| {
        let e = go(p, &path).unwrap_err();
        assert!(e.contains(want), "{e}");
    };
    let mut p = base();
    brd(&mut p)
        .tracks
        .values_mut()
        .for_each(|t| t.locked = true);
    fails(&p, "locked track of A");
    let mut p = base();
    pad(&mut p, "B", pt(20., 9.), 1.5);
    fails(&p, "pad 1 of P1");
    let mut p = board();
    via(&mut p, "A", pt(20., 10.));
    brd(&mut p).vias.values_mut().for_each(|v| v.locked = true);
    fails(&p, "locked via of A");
    let mut p = base();
    let zone = Zone {
        net: None,
        layers: vec![F_CU],
        outline: vec![pt(18., 8.), pt(22., 8.), pt(22., 9.9), pt(18., 9.9)],
        priority: 0,
        keepout: true,
        fill: Default::default(),
        filled_at: None,
    };
    brd(&mut p).zones.insert(ZoneId(1), zone);
    // The track itself runs through the keepout margin, so only the message matters here.
    fails(&p, "keepout");
    let e = go(&base(), &[pt(10., 9.8), pt(45., 9.8)]).unwrap_err();
    assert!(e.contains("board edge"), "{e}");
}
#[test]
fn no_room_between_the_path_and_a_wall() {
    // A runs between the path and a wall of locked copper across the whole board.
    let mut p = board();
    pad(&mut p, "A", pt(3., 10.), 0.5);
    pad(&mut p, "A", pt(37., 10.), 0.5);
    track(&mut p, "A", F_CU, &[pt(3., 10.), pt(37., 10.)]);
    track(&mut p, "W", F_CU, &[pt(0.4, 10.5), pt(39.6, 10.5)]);
    track(&mut p, "V", F_CU, &[pt(0.4, 5.), pt(39.6, 5.)]);
    for t in brd(&mut p).tracks.values_mut().skip(1) {
        t.locked = true;
    }
    let e = go(&p, &[pt(0.4, 9.8), pt(39.6, 9.8)]).unwrap_err();
    assert!(e.contains("track of") || e.contains("pad"), "{e}");
}
#[test]
fn shoved_tracks_do_not_leave_the_board() {
    let mut p = board();
    for (i, n) in ["A", "B"].iter().enumerate() {
        let y = 1.0 - 0.5 * i as f64;
        track(&mut p, n, F_CU, &[pt(3., y), pt(37., y)]);
    }
    let r = go(&p, &[pt(10., 1.3), pt(30., 1.3)]);
    // Below there is no room; a clean way around the end of the new track is allowed.
    if let Ok(e) = &r {
        check(&p, e);
    }
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: i64) -> i64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as i64
    }
}
/// Random clean boards: every accepted push passes the full check and keeps every connection.
#[test]
fn random_pushes_are_always_clean() {
    let (mut ok, mut shoved, mut failed) = (0u32, 0, 0u32);
    let mut spent = std::time::Duration::ZERO;
    for seed in 1..=60u64 {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut p = board();
        for i in 0..90 {
            let n = format!("N{}", i / 3);
            let at = Pt::new((4 + r.below(73)) * MM / 2, (4 + r.below(53)) * MM / 2);
            let mut q = p.clone();
            match r.below(6) {
                0 => pad(&mut q, &n, at, 0.6),
                1 => {
                    via(&mut q, &n, at);
                    track(&mut q, &n, B_CU, &[at, at + Pt::new(3 * MM, 3 * MM)]);
                    track(&mut q, &n, F_CU, &[at, at - Pt::new(3 * MM, 0)]);
                }
                k => {
                    let d = (1 + r.below(12)) * MM;
                    let way = [(d, 0), (0, d), (d, d), (d, -d), (d, d / 3)];
                    let (dx, dy) = way[r.below(5) as usize];
                    let to = at + Pt::new(dx, dy);
                    track(&mut q, &n, F_CU, &[at, to, to + Pt::new(d, 0)]);
                    if k == 5 {
                        // A branch from the middle of the first segment.
                        let mid = at + Pt::new(dx / 2, dy / 2);
                        track(&mut q, &n, F_CU, &[mid, mid + Pt::new(MM, -2 * MM)]);
                    }
                }
            }
            if dirt(&q).is_empty() {
                p = q;
            }
        }
        for _ in 0..8 {
            let at = |r: &mut Rng| Pt::new(MM + r.below(38 * MM), MM + r.below(28 * MM));
            let a = at(&mut r);
            let d = 2 * MM + r.below(12 * MM);
            let b = a + Pt::new(d, 0);
            let path = [a, b, b + Pt::new(d / 3, d / 3)];
            let t = std::time::Instant::now();
            let e = go(&p, &path);
            spent += t.elapsed();
            match e {
                Ok(e) => {
                    check(&p, &e);
                    ok += 1;
                    shoved += usize::from(!e.remove.is_empty() || !e.move_vias.is_empty());
                }
                Err(m) => {
                    assert!(!m.contains("break a connection") && !m.is_empty(), "{m}");
                    failed += 1;
                }
            }
        }
    }
    let mean = spent.as_secs_f64() * 1e3 / f64::from(ok + failed);
    println!("ok {ok}, of these shoved {shoved}, failed {failed}, mean {mean:.2} ms");
    assert!(shoved > 60, "{shoved}");
    assert!(cfg!(debug_assertions) || mean < 16.0, "{mean} ms");
}

fn pair_board(swap: bool) -> Project {
    let mut p = board();
    pad(&mut p, "P", pt(5., 9.), 1.);
    pad(&mut p, "N", pt(5., 11.), 1.);
    let (a, b) = if swap { ("N", "P") } else { ("P", "N") };
    pad(&mut p, a, pt(30., 19.), 1.);
    pad(&mut p, b, pt(30., 21.), 1.);
    p
}
fn pair_path() -> Vec<Pt> {
    vec![pt(5., 10.), pt(12., 10.), pt(22., 20.), pt(30., 20.)]
}
fn of<'a>(e: &'a Edit, n: &str) -> Vec<&'a Track> {
    e.tracks.iter().filter(|t| t.net == Some(net(n))).collect()
}
#[test]
fn pair_keeps_its_gap_and_joins_the_pads() {
    let mut p = pair_board(false);
    let rule = Rule {
        name: String::new(),
        scope: Scope::Pair(net("N"), net("P")),
        limits: Limits {
            pair_gap: Some(Nm(150_000)),
            clearance: Some(Nm(150_000)),
            ..Default::default()
        },
    };
    p.rules.insert(RuleId(1), rule);
    let e = pair(&p, &net("P"), &net("N"), F_CU, &pair_path()).unwrap();
    assert_eq!(rats(&check(&p, &e)), 0);
    assert!(all_45(&e), "{e:?}");
    let ends = |t: &Track| match t.seg {
        Seg::Line { a, b } | Seg::Arc { a, b, .. } => (a, b),
    };
    let mut gaps = Vec::new();
    for t in of(&e, "P") {
        let (a, b) = ends(t);
        let d = (of(&e, "N").iter())
            .map(|u| dist_seg_seg(a, b, ends(u).0, ends(u).1))
            .fold(f64::MAX, f64::min);
        gaps.push(d - 250_000.0);
    }
    let least = gaps.iter().copied().fold(f64::MAX, f64::min);
    assert!((150_000.0..150_010.0).contains(&least), "{gaps:?}");
    // Mitred corners: both tracks have the same shape, so nearly the same length.
    let q = applied(&p, &e);
    let len = |n| net_length(q.board.as_ref().unwrap(), &net(n)).0;
    assert!(
        (len("P") - len("N")).abs() < 10,
        "{} {}",
        len("P"),
        len("N")
    );
}
#[test]
fn pair_that_must_cross_or_is_blocked_fails() {
    let run = |p: &Project| pair(p, &net("P"), &net("N"), F_CU, &pair_path());
    let e = run(&pair_board(true)).unwrap_err();
    assert!(e.contains("cross"), "{e}");
    let mut p = pair_board(false);
    pad(&mut p, "X", pt(17., 15.), 1.);
    let e = run(&p).unwrap_err();
    assert!(e.contains('X'), "{e}");
    let mut p = pair_board(false);
    let limits = Limits {
        clearance: Some(Nm(300_000)),
        ..Default::default()
    };
    let rule = Rule {
        name: String::new(),
        scope: Scope::All,
        limits,
    };
    p.rules.insert(RuleId(1), rule);
    let e = run(&p).unwrap_err();
    assert!(e.contains("clearance"), "{e}");
    let p = pair_board(false);
    let u_turn = [pt(5., 10.), pt(15., 10.), pt(6., 10.5)];
    assert!(pair(&p, &net("P"), &net("N"), F_CU, &u_turn).is_err());
    assert!(pair(&p, &net("P"), &net("P"), F_CU, &pair_path()).is_err());
}
#[test]
fn pair_without_pads_starts_at_the_path() {
    let p = board();
    let e = pair(&p, &net("P"), &net("N"), F_CU, &pair_path()).unwrap();
    assert_eq!(e.tracks.len(), 6);
    assert_eq!(dirt(&applied(&p, &e)), vec![]);
}

fn long_net() -> Project {
    let mut p = board();
    pad(&mut p, "A", pt(5., 15.), 1.);
    pad(&mut p, "A", pt(35., 15.), 1.);
    track(&mut p, "A", F_CU, &[pt(5., 15.), pt(35., 15.)]);
    p
}
#[test]
fn tune_hits_the_target() {
    let p = long_net();
    for mm in [30.2, 31.0, 47.3, 90.0, 150.0] {
        let e = tune(&p, &net("A"), Nm::mm(mm)).unwrap();
        let q = check(&p, &e);
        assert_eq!(rats(&q), 0);
        let got = net_length(q.board.as_ref().unwrap(), &net("A")).to_mm();
        assert!((got - mm).abs() <= 0.05, "{got} for {mm}");
        assert!(all_45(&e), "{mm}");
    }
    assert_eq!(tune(&p, &net("A"), Nm::mm(30.04)), Ok(Edit::default()));
}
#[test]
fn tune_goes_around_copper_and_keeps_branches() {
    let mut p = long_net();
    pad(&mut p, "A", pt(20., 25.), 1.);
    track(&mut p, "A", F_CU, &[pt(20., 15.), pt(20., 25.)]);
    for x in [8., 14., 26., 31.] {
        via(&mut p, "B", pt(x, 16.5));
        via(&mut p, "B", pt(x + 1., 13.));
    }
    let e = tune(&p, &net("A"), Nm::mm(60.)).unwrap();
    let q = check(&p, &e);
    assert_eq!(rats(&q) - rats(&board()), rats(&p));
    let got = net_length(q.board.as_ref().unwrap(), &net("A")).to_mm();
    assert!((got - 60.).abs() <= 0.05, "{got}");
    // Copper of one net may only meet at joints: a shortcut would make the length a lie.
    let ts: Vec<_> = q.board.as_ref().unwrap().tracks.values().collect();
    for (i, t) in ts.iter().enumerate() {
        for u in &ts[..i] {
            let (Seg::Line { a, b }, Seg::Line { a: c, b: d }) = (&t.seg, &u.seg) else {
                panic!()
            };
            let joined =
                [a, b].iter().any(|x| [c, d].contains(x)) || [c, d].contains(&&pt(20., 15.));
            let short = |a: &Pt, b: &Pt| dist(*a, *b) < 1e6;
            assert!(
                joined || short(a, b) || short(c, d) || dist_seg_seg(*a, *b, *c, *d) >= 250_000.0,
                "{t:?} {u:?}"
            );
        }
    }
}
#[test]
fn tune_reports_too_long_and_no_room() {
    let p = long_net();
    let e = tune(&p, &net("A"), Nm::mm(20.)).unwrap_err();
    assert!(e.contains("already 30.000"), "{e}");
    let mut p = long_net();
    for y in [14.5, 15.5] {
        track(&mut p, "W", F_CU, &[pt(2., y), pt(38., y)]);
    }
    brd(&mut p).footprints.values_mut().for_each(|f| {
        f.footprint.pads[0].size = pt(0.3, 0.3);
    });
    assert_eq!(dirt(&p), vec![]);
    let e = tune(&p, &net("A"), Nm::mm(40.)).unwrap_err();
    assert!(e.contains("30.000"), "{e}");
    // Room for some, not for all: the message gives a length that can be asked for.
    let mut p = long_net();
    for y in [13., 17.] {
        track(&mut p, "W", F_CU, &[pt(2., y), pt(38., y)]);
    }
    let e = tune(&p, &net("A"), Nm::mm(400.)).unwrap_err();
    let best: f64 = e.split_whitespace().rev().nth(1).unwrap().parse().unwrap();
    assert!(best > 40., "{e}");
    check(&p, &tune(&p, &net("A"), Nm::mm(best)).unwrap());
    let mut p = long_net();
    brd(&mut p)
        .tracks
        .values_mut()
        .for_each(|t| t.locked = true);
    assert!(tune(&p, &net("A"), Nm::mm(40.)).is_err());
}
#[test]
fn length_follows_arcs() {
    let mut p = board();
    track(&mut p, "A", F_CU, &[pt(0., 0.), pt(3., 4.)]);
    let (o, r) = (pt(10., 10.), 5.0);
    let on = |deg: f64| {
        let t = deg.to_radians();
        o + pt(r * t.cos(), r * t.sin())
    };
    // 270 degrees, with the middle point off centre.
    track(&mut p, "A", F_CU, &[on(0.), on(270.)]);
    brd(&mut p).tracks.get_mut(&TrackId(2)).unwrap().seg = Seg::Arc {
        a: on(0.),
        mid: on(200.),
        b: on(270.),
    };
    let want = 5.0 + 1.5 * std::f64::consts::PI * r;
    let got = net_length(p.board.as_ref().unwrap(), &net("A")).to_mm();
    assert!((got - want).abs() < 1e-4, "{got} {want}");
    assert_eq!(net_length(p.board.as_ref().unwrap(), &net("Z")), Nm(0));
}
#[test]
fn no_board_is_an_error() {
    let p = Project::default();
    assert!(go(&p, &pair_path()).is_err() && tune(&p, &net("A"), Nm(1)).is_err());
    assert!(pair(&p, &net("A"), &net("B"), F_CU, &pair_path()).is_err());
}
