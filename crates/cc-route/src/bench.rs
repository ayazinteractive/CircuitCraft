//! Boards as people design them, generated in code. Run with
//! `cargo test --release -p cc-route bench -- --ignored --nocapture --test-threads 1`.
use super::*;
use std::time::Instant;
mod boards;
mod more;
use boards::{Bench, FOUR, G1, Land, P2, fine, in_the_way, net, rect, tight_usb, usb, with_pairs};

/// Fills the pours by hand: this crate does not pour. They have no spokes and no teardrops; `cc-engine` tests those.
fn filled(mut p: Project) -> Project {
    let drc = Drc::new(&p);
    let Some(b) = &mut p.board else { return p };
    let cu = copper_layers(b);
    let mut bare = b.clone();
    bare.outline.clear();
    let shapes = board_shapes(&bare, &cu);
    for z in b.zones.values_mut().filter(|z| !z.keepout) {
        let l = z.layers[0];
        let at = cu.iter().position(|c| *c == l).unwrap();
        z.fill = [(l, to_be_poured(&bare, z, l, at, &shapes, &drc))].into();
        z.filled_at = Some(1);
    }
    p
}
fn mcu(cu: &[LayerId]) -> Project {
    filled(boards::mcu(cu))
}
fn bga() -> Project {
    filled(boards::bga())
}
fn balls(n: usize, pitch: f64, ball: f64, rings: usize, cu: &[LayerId], limits: Limits) -> Project {
    filled(boards::balls(n, pitch, ball, rings, cu, limits))
}

/// Length of the shortest tree over the pads of the nets without a pour.
fn spanning(p: &Project, routed: &dyn Fn(&NetName) -> bool) -> f64 {
    let mut pins: BTreeMap<NetName, Vec<Pt>> = BTreeMap::new();
    for f in p.board.as_ref().unwrap().footprints.values() {
        for pad in &f.footprint.pads {
            if let Some(n) = f.nets.get(&pad.number).filter(|n| routed(n)) {
                let at = place(pad.at, f.at, f.rot, f.back);
                pins.entry(n.clone()).or_default().push(at);
            }
        }
    }
    let mut sum = 0.;
    for mut pts in pins.into_values() {
        let mut tree = vec![pts.remove(0)];
        while !pts.is_empty() {
            let far = |q: &Pt| tree.iter().map(|t| dist(*t, *q)).fold(f64::MAX, f64::min);
            let (i, d) = (pts.iter().map(far).enumerate())
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            sum += d;
            tree.push(pts.remove(i));
        }
    }
    sum / 1e6
}
/// Tracks that do not run at a multiple of 45 degrees.
fn askew(r: &RouteResult) -> usize {
    let bad = |t: &&Track| match t.seg {
        Seg::Line { a, b } => {
            let (dx, dy) = ((b.x - a.x).0.abs(), (b.y - a.y).0.abs());
            dx != 0 && dy != 0 && dx != dy
        }
        Seg::Arc { .. } => true,
    };
    r.tracks.iter().filter(bad).count()
}
/// Corners between two tracks, and places where two tracks of a net meet at less than 90 degrees, both outside
/// pads and vias.
fn corners(p: &Project, r: &RouteResult) -> (usize, usize) {
    let b = p.board.as_ref().unwrap();
    let cu: Vec<LayerId> = b.layers.iter().map(|l| l.id).collect();
    let pads: Vec<Shape> = board_shapes(b, &cu).into_iter().filter(|s| s.pad).collect();
    let mut at: BTreeMap<(LayerId, Pt), Vec<(i64, i64)>> = BTreeMap::new();
    for t in &r.tracks {
        let e = flatten(&t.seg);
        for (a, b) in [(e[0], e[1]), (e[1], e[0])] {
            let way = ((b.x - a.x).0, (b.y - a.y).0);
            at.entry((t.layer, a)).or_default().push(way);
        }
    }
    at.retain(|(l, p), _| {
        !r.vias.iter().any(|v| v.at == *p)
            && !pads
                .iter()
                .any(|s| s.layers.iter().any(|i| cu[*i] == *l) && s.dist_seg(*p, *p) == 0.)
    });
    let dot = |a: &(i64, i64), b: &(i64, i64)| {
        i128::from(a.0) * i128::from(b.0) + i128::from(a.1) * i128::from(b.1)
    };
    let turn = |v: &&Vec<(i64, i64)>| {
        v.len() == 2 && {
            let c =
                i128::from(v[0].0) * i128::from(v[1].1) - i128::from(v[0].1) * i128::from(v[1].0);
            c != 0
        }
    };
    let sharp = |v: &&Vec<(i64, i64)>| (0..v.len()).any(|i| (0..i).any(|j| dot(&v[i], &v[j]) > 0));
    (
        at.values().filter(turn).count(),
        at.values().filter(sharp).count(),
    )
}
struct Score {
    failed: usize,
    /// Track length over the spanning tree length, for the routed nets without a pour.
    ratio: f64,
    new: Vec<Finding>,
}
fn measure(name: &str, p: &Project) -> Score {
    let start = Instant::now();
    let r = tests::run(p);
    let time = start.elapsed();
    let (_, new) = tests::apply(p, &r);
    let mut count: BTreeMap<&NetName, usize> = BTreeMap::new();
    let b = p.board.as_ref().unwrap();
    let nets = b.footprints.values().flat_map(|f| f.nets.values());
    nets.for_each(|n| *count.entry(n).or_default() += 1);
    let total = count.values().filter(|c| **c > 1).count();
    let failed: BTreeSet<&NetName> = r.failed.iter().map(|f| &f.0).collect();
    let poured = |n: &NetName| b.zones.values().any(|z| z.net.as_ref() == Some(n));
    let ours = |n: &NetName| !poured(n) && !failed.contains(n);
    let len = |all: bool| -> f64 {
        let own = r
            .tracks
            .iter()
            .filter(|t| all || t.net.as_ref().is_some_and(ours));
        own.map(|t| {
            flatten(&t.seg)
                .windows(2)
                .map(|w| dist(w[0], w[1]))
                .sum::<f64>()
        })
        .sum::<f64>()
            / 1e6
    };
    let bound = spanning(p, &ours);
    let ratio = len(false) / bound;
    println!(
        "{name:<14} {}/{total} nets, {} vias, {} tracks, {:.0} mm ({:.0} on nets without a pour, MST {bound:.0}, ratio {ratio:.3}), {time:.2?}, {} new findings, {} askew, {:?} (corners, acute)",
        total - failed.len(),
        r.vias.len(),
        r.tracks.len(),
        len(true),
        len(false),
        new.len(),
        askew(&r),
        corners(p, &r)
    );
    for o in r.open.iter().take(6) {
        println!("    {} {}: {}", o.net.0, o.pin, o.why);
    }
    for m in &r.messages {
        println!("    {m}");
    }
    for f in r.failed.iter().take(12) {
        println!("    {}: {}", f.0.0, f.1);
    }
    Score {
        failed: failed.len(),
        ratio,
        new,
    }
}
#[test]
fn a_narrow_track_leaves_a_fine_pitch_pad_and_widens_again() {
    let mut b = Bench::new(20., 10., &[F_CU, B_CU], Limits::default());
    b.class(&["P"], (0.2, 0.5, 3.));
    let row = |n: usize| -> Vec<Land> {
        let at = |i: usize| (format!("{i}"), 0., i as f64 * 0.5, 1.5, 0.3, None);
        (0..n).map(at).collect()
    };
    b.put(&row(5), (4., 4.), 0, &["A", "B", "P", "C", "D"]);
    b.chip((15., 5.), 0, "P", "");
    let r = tests::run(&b.p);
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    assert_eq!(tests::apply(&b.p, &r).1, vec![]);
    let (mut wide, mut narrow) = (0., 0.);
    for t in &r.tracks {
        let Seg::Line { a, b } = t.seg else { continue };
        if t.width == Nm::mm(0.5) {
            wide += dist(a, b) / 1e6;
        } else {
            assert_eq!(t.width, Nm::mm(0.2));
            assert!(a.x.max(b.x) < Nm::mm(6.));
            narrow += dist(a, b) / 1e6;
        }
    }
    assert!(wide > 7. && narrow > 0. && narrow < 2., "{wide} {narrow}");
}
#[test]
fn surface_pads_reach_a_plane_through_a_via_beside_them() {
    let mut b = Bench::new(40., 10., &[F_CU, G1, P2, B_CU], Limits::default());
    b.chip((4., 5.), 0, "GND", "");
    b.chip((36., 5.), 0, "GND", "");
    b.zone("GND", G1);
    b.p = filled(b.p);
    let r = tests::run(&b.p);
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    assert_eq!((r.vias.len(), tests::apply(&b.p, &r).1), (2, vec![]));
    let pads = board_shapes(b.p.board.as_ref().unwrap(), &[F_CU]);
    for v in &r.vias {
        let gap = pads
            .iter()
            .filter(|s| s.pad)
            .map(|s| s.dist_seg(v.at, v.at));
        assert!(gap.fold(f64::MAX, f64::min) >= v.size.0 as f64 / 2.);
    }
    let len = |t: &Track| {
        flatten(&t.seg)
            .windows(2)
            .map(|w| dist(w[0], w[1]))
            .sum::<f64>()
    };
    assert!(
        r.tracks.iter().map(len).sum::<f64>() < 3e6,
        "{:?}",
        r.tracks
    );
}
/// Two bars of copper on both layers, one above the other, `gap` mm apart around y = 5 mm.
fn channel(gap: f64) -> Bench {
    let mut b = Bench::new(20., 10., &[F_CU], Limits::default());
    let h = 5. - gap / 2.;
    let bar = |y| [("1".to_string(), 0., 0., 6., h, None::<f64>)].map(|l| (l, (10., y)));
    for (l, at) in [bar(h / 2.), bar(10. - h / 2.)].concat() {
        b.put(&[l], at, 0, &[""]);
    }
    b
}
#[test]
fn a_track_runs_in_the_middle_of_a_gap() {
    let mut b = channel(1.1);
    // The straight line between the pads would pass close to the upper bar.
    b.chip((2., 4.8), 0, "", "A");
    b.chip((18., 4.8), 0, "A", "");
    let r = tests::run(&b.p);
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    for t in &r.tracks {
        let e = flatten(&t.seg);
        let (x0, x1) = (e[0].x.min(e[1].x).to_mm(), e[0].x.max(e[1].x).to_mm());
        if x0 < 13. && x1 > 7. {
            assert!((e[0].y.to_mm() - 5.).abs() < 0.11, "{t:?}");
        }
    }
}
#[test]
fn a_net_without_room_names_the_net_in_its_way() {
    let mut b = channel(0.8);
    b.chip((2., 3.), 0, "", "A");
    b.chip((18., 3.), 0, "A", "");
    b.chip((2., 7.), 0, "", "B");
    b.chip((18., 7.), 0, "B", "");
    let r = tests::run(&b.p);
    let other = if r.failed[0].0 == net("A") { "B" } else { "A" };
    assert_eq!((r.failed.len(), r.tracks.is_empty()), (1, false));
    assert!(
        r.failed[0]
            .1
            .ends_with(&format!("crosses the tracks of {other}")),
        "{:?}",
        r.failed
    );
}
#[test]
fn rivals_find_their_ways_and_the_result_repeats() {
    let p = tests::dense();
    let mut last = 0.0;
    let mut steps = 0;
    let mut progress = |v: f32| {
        assert!((last..=1.0).contains(&v), "{last} {v}");
        steps += i32::from(v > last);
        last = v;
    };
    let q = RouteRequest::default();
    let a = autoroute(&p, &q, &mut progress, &Cancel::default());
    let b = autoroute(&p, &q, &mut |_| {}, &Cancel::default());
    assert_eq!(
        (&a.tracks, &a.vias, &a.failed),
        (&b.tracks, &b.vias, &b.failed)
    );
    assert_eq!(askew(&a), 0);
    assert!(last == 1.0 && steps > 20, "{last} {steps}");
}
#[test]
fn the_boards_are_clean_before_routing() {
    for (name, p) in boards::boards().map(|(n, p)| (n, filled(p))) {
        let bad = Drc::new(&p).check(&Cancel::default());
        assert!(bad.is_empty(), "{name}: {bad:#?}");
    }
}
/// Four of the 4-layer boards on one panel-sized board: 249 nets.
fn large() -> Project {
    let mut p = mcu(&[F_CU, G1, P2, B_CU]);
    let b = p.board.as_mut().unwrap();
    let one = std::mem::take(&mut b.footprints);
    b.outline[0].kind = DrawingKind::Poly(Poly {
        outer: rect(0., 0., 132., 112.),
        holes: vec![],
    });
    let mut zones = std::mem::take(&mut b.zones);
    for k in 0..4u128 {
        let by = Pt::mm(66. * (k % 2) as f64, 56. * (k / 2) as f64);
        for (id, f) in &one {
            let mut f = f.clone();
            f.at = f.at + by;
            for n in f
                .nets
                .values_mut()
                .filter(|n| !["GND", "3V3"].contains(&n.0.as_str()))
            {
                n.0 = format!("{}_{k}", n.0);
            }
            b.footprints.insert(FootprintId(id.0 + 1000 * k), f);
        }
    }
    for z in zones.values_mut() {
        let Some(n) = z.net.clone() else { continue };
        let mut bench = Bench {
            p: std::mem::take(&mut p),
            next: 1,
        };
        bench.zone(&n.0, z.layers[0]);
        p = bench.p;
    }
    filled(p)
}
#[test]
#[ignore = "slow without --release"]
fn bench_large() {
    assert_eq!(measure("large", &large()).new, vec![]);
    assert_eq!(measure("dense", &tests::dense()).new, vec![]);
    assert_eq!(measure("usb pairs", &usb(0.2, None)).new, vec![]);
    assert_eq!(measure("bga 0.5 mm", &hopeless()).new, vec![]);
}
#[test]
#[ignore = "slow without --release"]
fn cancel_is_quick() {
    let mut worst = 0.0f64;
    let boards = [mcu(&[F_CU, B_CU]), hopeless(), usb(0.2, None)];
    let times = [1, 20, 50, 100, 200, 400, 600, 800, 1000, 1200, 1500];
    for (p, ms) in boards.iter().flat_map(|p| times.map(|ms| (p, ms))) {
        let c = Cancel::default();
        let (d, start) = (c.clone(), Instant::now());
        let timer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            d.cancel();
            Instant::now()
        });
        let r = autoroute(p, &RouteRequest::default(), &mut |_| {}, &c);
        let end = Instant::now();
        let at = timer.join().unwrap();
        if end > at {
            assert!(r.tracks.is_empty() && !r.failed.is_empty());
            worst = worst.max((end - at).as_secs_f64() * 1e3);
        }
        println!("cancel at {ms} ms, whole run {:.0?}", start.elapsed());
    }
    println!("longest wait after cancel: {worst:.1} ms");
    assert!(worst < 50.0);
}
#[test]
#[ignore = "slow without --release"]
fn bench_all() {
    for (name, p) in boards::boards().map(|(n, p)| (n, filled(p))) {
        let s = measure(name, &p);
        assert_eq!((s.failed, s.new), (0, vec![]), "{name}");
        assert!(s.ratio < 1.2, "{name}: {}", s.ratio);
    }
}

/// A BGA with 8 x 8 balls at 0.5 mm: nothing fits between its balls with these rules.
fn hopeless() -> Project {
    let limits = Limits {
        clearance: Some(Nm::mm(0.1)),
        width: Some((Nm::mm(0.1), Nm::mm(0.1), Nm::mm(3.))),
        via: Some((Nm::mm(0.45), Nm::mm(0.2))),
        ..Default::default()
    };
    let mut b = Bench::new(30., 24., &[F_CU, G1, P2, B_CU], limits);
    let name = |i: usize| format!("S{i}");
    let at = |i: usize| (i as f64 - 3.5) * 0.5;
    let balls: Vec<Land> = (0..64)
        .map(|i| (format!("{}", i + 1), at(i % 8), at(i / 8), 0.3, 0.3, None))
        .collect();
    let nets: Vec<String> = (0..64).map(name).collect();
    let nets: Vec<&str> = nets.iter().map(String::as_str).collect();
    b.put(&balls, (8., 10.), 0, &nets);
    b.header((18., 3.), 4, &nets[..32]);
    b.p
}

#[test]
fn a_hopeless_bga_says_what_does_not_fit() {
    let p = hopeless();
    let r = tests::run(&p);
    assert_eq!(tests::apply(&p, &r).1, vec![]);
    // The outer balls get out, the inner ones do not.
    let open: BTreeSet<&str> = r.open.iter().map(|o| o.net.0.as_str()).collect();
    let inner = |i: usize| (1..7).contains(&(i % 8)) && (1..7).contains(&(i / 8));
    for i in 0..32 {
        let mine: Vec<_> = r
            .open
            .iter()
            .filter(|o| o.net == net(&format!("S{i}")))
            .collect();
        assert_eq!(
            open.contains(format!("S{i}").as_str()),
            inner(i),
            "S{i}: {mine:?}"
        );
    }
    let one = r.open.iter().find(|o| o.pin == "X1.19").unwrap();
    println!("{}", one.why);
    assert!(
        one.why
            .contains("a 0.1 mm track with 0.1 mm clearance needs 0.3 mm"),
        "{one:?}"
    );
    assert!(one.why.contains("are 0.2 mm apart"), "{one:?}");
    assert!(
        one.why
            .contains("no via fits beside the pad: a 0.46 mm/0.2 mm via"),
        "{one:?}"
    );
}
#[test]
fn a_pair_is_routed_side_by_side() {
    let p = usb(0.2, Some((Nm::mm(1.), Nm::mm(100.))));
    let s = measure("usb", &p);
    assert_eq!((s.failed, s.new), (0, vec![]));
    let r = tests::run(&p);
    assert_eq!(r.messages, Vec::<String>::new());
    let again = tests::run(&p);
    assert_eq!((&r.tracks, &r.vias), (&again.tracks, &again.vias));
}
#[test]
fn the_shorter_track_of_a_pair_gets_a_meander() {
    // The ways are 14.18 / 15.68 mm and 32.25 / 33.75 mm long.
    let mut p = usb(0.2, Some((Nm::mm(33.2), Nm::mm(33.8))));
    let first = p.rules.values_mut().find(|r| r.name == "D_N").unwrap();
    first.limits.length = Some((Nm::mm(15.2), Nm::mm(15.8)));
    let s = measure("usb, equal", &p);
    assert_eq!((s.failed, s.new), (0, vec![]));
}

#[test]
fn a_pair_far_from_the_origin_is_routed_the_same_way() {
    let near = usb(0.2, None);
    let by = Pt::new(1_000_000_000_000, -1_000_000_000_000);
    let mut far = near.clone();
    let b = far.board.as_mut().unwrap();
    b.footprints.values_mut().for_each(|f| f.at = f.at + by);
    if let DrawingKind::Poly(p) = &mut b.outline[0].kind {
        p.outer.iter_mut().for_each(|p| *p = *p + by);
    }
    let (a, z) = (tests::run(&near), tests::run(&far));
    assert_eq!((&a.failed, &a.messages), (&vec![], &vec![]));
    assert_eq!((&z.failed, &z.messages), (&vec![], &vec![]));
    assert_eq!(
        (a.tracks.len(), a.vias.len()),
        (z.tracks.len(), z.vias.len())
    );
    assert_eq!(tests::apply(&far, &z).1, vec![]);
}
/// A wall on both layers leaves no way that is wide enough for a pair.
#[test]
fn a_pair_without_a_way_is_routed_as_two_tracks_and_says_so() {
    let mut p = usb(0.2, None);
    let b = p.board.as_mut().unwrap();
    for (k, y, h) in [(1, 0., 8.), (2, 8.5, 6.5), (3, 15.5, 14.5)] {
        let zone = Zone {
            net: None,
            layers: vec![F_CU, B_CU],
            outline: rect(9., y, 1., h),
            priority: 0,
            keepout: true,
            fill: Default::default(),
            filled_at: None,
        };
        b.zones.insert(ZoneId(k), zone);
    }
    let r = tests::run(&p);
    let m = "D_N and D_P are routed as separate tracks, not as a pair: ";
    assert!(r.messages[0].starts_with(m), "{:?}", r.messages);
    let fits = "tracks up to 0.08 mm wide with a gap of 0.2 mm would find a way";
    assert!(r.messages[0].ends_with(fits), "{:?}", r.messages);
    let single = |n: &str| !r.open.iter().any(|o| o.net == net(n));
    assert!(single("D_N") && single("D_P"), "{:?}", r.open);
    // By name, in a class with a gap.
    let mut p = usb(0.2, None);
    p.rules.retain(|_, r| !matches!(r.scope, Scope::Pair(..)));
    assert_eq!(
        pairs::find(&p, &[(net("DP"), vec![]), (net("DM"), vec![])].into()),
        vec![]
    );
    let class = NetClass {
        soft_width: false,
        soft_via: false,

        name: "usb".into(),
        nets: vec![net("D_P"), net("D_N"), net("DP"), net("DM")],
        limits: Limits {
            pair_gap: Some(Nm::mm(0.2)),
            ..Default::default()
        },
        vias: Default::default(),
    };
    p.classes.insert(ClassId(1), class);
    let all = ["D_P", "D_N", "DP", "DM"].map(|n| (net(n), vec![])).into();
    let want = vec![(net("DP"), net("DM")), (net("D_P"), net("D_N"))];
    assert_eq!(pairs::find(&p, &all), want);
}
#[test]
fn what_can_be_routed_of_a_net_is_routed() {
    // The third pad of A stands in a fence on both layers.
    let mut b = Bench::new(30., 20., &[F_CU, B_CU], Limits::default());
    for x in [4., 10.] {
        b.chip((x, 4.), 0, "A", "");
    }
    b.chip((22., 14.), 0, "A", "");
    for (x, y, w, h) in [
        (21.5, 11.6, 5., 0.5),
        (21.5, 16.4, 5., 0.5),
        (19., 14., 0.5, 5.),
        (24., 14., 0.5, 5.),
    ] {
        b.put(
            &[("1".into(), 0., 0., w, h, Some(0.3))],
            (x, y),
            0,
            &["GND"],
        );
    }
    let b = &mut b;
    b.p.board
        .as_mut()
        .unwrap()
        .footprints
        .values_mut()
        .skip(3)
        .for_each(|f| {
            f.nets.values_mut().for_each(|n| *n = net("W"));
        });
    let r = tests::run(&b.p);
    let open: Vec<&str> = r
        .open
        .iter()
        .filter(|o| o.net == net("A"))
        .map(|o| o.pin.as_str())
        .collect();
    assert_eq!(open, ["X3.1"], "{:?}", r.open);
    let a = r.failed.iter().find(|f| f.0 == net("A")).unwrap();
    assert!(a.1.starts_with("1 of 3 pins stay open, X3.1: "), "{a:?}");
    assert!(r.tracks.iter().any(|t| t.net == Some(net("A"))));
    assert_eq!(tests::apply(&b.p, &r).1, vec![]);
}
