use crate::drop::{self, Report, limit, resistivity};
use cc_model::*;

fn net() -> NetName {
    NetName("VCC".into())
}
/// Two copper layers of 35 µm, 1.5 mm apart.
pub fn board() -> Board {
    let layer = |id, kind, um: i64, er| Layer {
        id: LayerId(id),
        name: format!("L{id}"),
        kind,
        thickness: Nm(um * 1000),
        epsilon_r: er,
    };
    Board {
        layers: vec![
            layer(0, LayerKind::Copper, 35, None),
            layer(100, LayerKind::Dielectric, 1465, Some(4.5)),
            layer(31, LayerKind::Copper, 35, None),
        ],
        ..Default::default()
    }
}
/// A part with one pad on the front.
pub fn pad(b: &mut Board, id: u128, name: &str, at: Pt, size: Pt, net: NetName) {
    let pad = Pad {
        number: "1".into(),
        at: Pt::default(),
        rot: Angle(0),
        size,
        shape: PadShape::Rect,
        drill: None,
        layers: vec![F_CU],
        margin: Default::default(),
    };
    let part = Placed {
        symbol: None,
        designator: name.into(),
        footprint: Footprint {
            pads: vec![pad],
            ..Default::default()
        },
        at,
        rot: Angle(0),
        back: false,
        locked: false,
        nets: [("1".to_string(), net)].into(),
        not_fitted: false,
        value: String::new(),
    };
    b.footprints.insert(FootprintId(id), part);
}
pub fn track(b: &mut Board, layer: LayerId, width: f64, from: Pt, to: Pt, net: NetName) {
    let seg = Seg::Line { a: from, b: to };
    let t = Track {
        net: Some(net),
        layer,
        width: Nm::mm(width),
        seg,
        locked: false,
    };
    b.tracks.insert(TrackId(b.tracks.len() as u128 + 1), t);
}
pub fn zone(b: &mut Board, layer: LayerId, lo: Pt, hi: Pt, net: NetName) {
    let outline = vec![lo, Pt { x: hi.x, y: lo.y }, hi, Pt { x: lo.x, y: hi.y }];
    let poly = Poly {
        outer: outline.clone(),
        holes: vec![],
    };
    let z = Zone {
        net: Some(net),
        layers: vec![layer],
        outline,
        priority: 0,
        keepout: false,
        fill: [(layer, vec![poly])].into(),
        filled_at: Some(1),
    };
    b.zones.insert(ZoneId(b.zones.len() as u128 + 1), z);
}
fn supply(amps: f64) -> PowerNet {
    let end = |id, value| Terminal {
        footprint: FootprintId(id),
        pad: "1".into(),
        value,
    };
    PowerNet {
        net: net(),
        sources: vec![end(1, 5.0)],
        loads: vec![end(2, amps)],
        temperature: 20.0,
        rise: 10.0,
        plating: Nm(25_000),
        max_drop: None,
    }
}
fn run(b: &Board, set: &PowerNet) -> Report {
    drop::check(b, set, &|f, p| format!("P{}.{p}", f.0), &Cancel::default()).unwrap()
}
/// Milliohms per square of 35 µm at 20 °C.
fn square() -> f64 {
    resistivity(20.0) / 35e-6 * 1e3
}
fn near(what: &str, got: f64, want: f64, percent: f64) {
    let e = 100.0 * (got / want - 1.0);
    println!("{what}: {got:.4}, formula {want:.4}, {e:+.2} %");
    assert!(e.abs() <= percent, "{what}: {got} instead of {want}");
}
#[test]
fn a_plain_track_has_its_length_over_its_width() {
    for (dx, dy) in [(50.0, 0.0), (40.0, 30.0), (0.0, 50.0), (35.355, 35.355)] {
        let mut b = board();
        let (from, to) = (Pt::mm(3.0, 4.0), Pt::mm(3.0 + dx, 4.0 + dy));
        pad(&mut b, 1, "J1", from, Pt::mm(0.5, 0.5), net());
        pad(&mut b, 2, "U1", to, Pt::mm(0.5, 0.5), net());
        track(&mut b, F_CU, 0.5, from, to, net());
        let r = run(&b, &supply(2.0));
        println!("{} cells of {} mm", r.cells, r.cell);
        // From the edge of one pad to the edge of the other, at most half a pad off in a slanted track.
        let (near_pads, far) = (r.loads[0].drop * 1e3 / 2.0 / square(), 50.0 / 0.5 - 1.0);
        near("squares", near_pads, far, 1.0);
        assert!(r.loads[0].error < 0.02 * r.loads[0].drop);
        near("source", r.sources[0].amps, 2.0, 1e-4);
        near("track", r.tracks[0].amps, 2.0, 1.0);
        near("watts", r.watts, 2.0 * r.loads[0].drop, 0.01);
    }
}
#[test]
fn a_square_of_copper_is_one_square() {
    let mut b = board();
    // Pads along two whole sides, so the current is even.
    pad(
        &mut b,
        1,
        "J1",
        Pt::mm(-0.5, 10.0),
        Pt::mm(1.0, 20.0),
        net(),
    );
    pad(
        &mut b,
        2,
        "U1",
        Pt::mm(20.5, 10.0),
        Pt::mm(1.0, 20.0),
        net(),
    );
    zone(&mut b, F_CU, Pt::mm(0.0, 0.0), Pt::mm(20.0, 20.0), net());
    let r = run(&b, &supply(1.0));
    near("one square", r.loads[0].drop * 1e3, square(), 2.0);
    let map = &r.map[0];
    let middle = map
        .cells
        .iter()
        .filter(|c| (8.0..12.0).contains(&(map.columns[c.0] as f64 / 1e6)));
    // 1 A over 20 mm.
    for c in middle {
        assert!((c.3 - 0.05).abs() < 0.001, "{c:?}");
    }
    // Warmer copper has more resistance.
    let warm = run(
        &b,
        &PowerNet {
            temperature: 70.0,
            ..supply(1.0)
        },
    );
    near(
        "at 70 °C",
        warm.loads[0].drop / r.loads[0].drop,
        1.1965,
        0.01,
    );
}
#[test]
fn a_via_adds_its_barrel() {
    let drop = |vias: u32| {
        let mut b = board();
        pad(&mut b, 1, "J1", Pt::mm(0.0, 0.0), Pt::mm(1.0, 1.0), net());
        pad(&mut b, 2, "U1", Pt::mm(30.0, 0.0), Pt::mm(1.0, 1.0), net());
        track(
            &mut b,
            F_CU,
            1.0,
            Pt::mm(0.0, 0.0),
            Pt::mm(10.0, 0.0),
            net(),
        );
        track(
            &mut b,
            if vias > 0 { B_CU } else { F_CU },
            1.0,
            Pt::mm(10.0, 0.0),
            Pt::mm(20.0, 0.0),
            net(),
        );
        track(
            &mut b,
            F_CU,
            1.0,
            Pt::mm(20.0, 0.0),
            Pt::mm(30.0, 0.0),
            net(),
        );
        for i in 0..vias {
            let v = Via {
                net: Some(net()),
                at: Pt::mm(10.0 + 10.0 * f64::from(i), 0.0),
                size: Nm::mm(0.6),
                drill: Nm::mm(0.3),
                from: F_CU,
                to: B_CU,
                locked: false,
                finish: Default::default(),
            };
            b.vias.insert(ViaId(u128::from(i) + 1), v);
        }
        run(&b, &supply(1.0))
    };
    let (flat, two) = (drop(0), drop(2));
    let barrel = resistivity(20.0) * 1.5e-3 / (std::f64::consts::PI * 25e-6 * 275e-6) * 1e3;
    let more = (two.loads[0].drop - flat.loads[0].drop) * 1e3;
    // Around each barrel the current gathers in the tracks, but the hole takes the place of some track.
    near("two barrels", more, 2.0 * barrel, 3.0);
    assert_eq!(two.vias.len(), 2);
    near("via current", two.vias[0].amps, 1.0, 0.1);
}
#[test]
fn two_round_spots_in_a_wide_sheet() {
    let mut b = board();
    zone(
        &mut b,
        F_CU,
        Pt::mm(-40.0, -40.0),
        Pt::mm(40.0, 40.0),
        net(),
    );
    for (id, x) in [(1, -5.0), (2, 5.0)] {
        pad(&mut b, id, "J", Pt::mm(x, 0.0), Pt::mm(4.0, 4.0), net());
    }
    let pads = b
        .footprints
        .values_mut()
        .flat_map(|f| &mut f.footprint.pads);
    pads.for_each(|p| p.shape = PadShape::Round);
    let r = run(&b, &supply(1.0));
    let l = &r.loads[0];
    println!("± {} mV, {} cells of {} mm", l.error * 1e3, r.cells, r.cell);
    // acosh(distance / diameter) / pi squares in a sheet without end; the edges add about 1 %.
    near(
        "spots",
        l.drop * 1e3,
        2.5_f64.acosh() / std::f64::consts::PI * square(),
        3.0,
    );
    assert!(l.error < 0.03 * l.drop);
}
#[test]
fn what_cannot_be_solved_says_why() {
    let mut b = board();
    pad(&mut b, 1, "J1", Pt::mm(0.0, 0.0), Pt::mm(1.0, 1.0), net());
    pad(&mut b, 2, "U1", Pt::mm(30.0, 0.0), Pt::mm(1.0, 1.0), net());
    let fail = |b: &Board, s: &PowerNet| {
        drop::check(b, s, &|f, p| format!("P{}.{p}", f.0), &Cancel::default()).unwrap_err()
    };
    let e = fail(&b, &supply(1.0));
    assert!(e.contains("P2.1") && e.contains("no copper"), "{e}");
    let mut s = supply(1.0);
    s.loads[0].pad = "7".into();
    assert!(fail(&b, &s).contains("P2.7"));
    zone(&mut b, F_CU, Pt::mm(-1.0, -1.0), Pt::mm(31.0, 1.0), net());
    assert!(run(&b, &supply(1.0)).loads[0].drop > 0.0);
    b.zones.values_mut().for_each(|z| z.filled_at = None);
    assert!(fail(&b, &supply(1.0)).contains("pour.fill"));
    let cancel = Cancel::default();
    cancel.cancel();
    b.zones.values_mut().for_each(|z| z.filled_at = Some(1));
    assert!(drop::check(&b, &supply(1.0), &|_, _| String::new(), &cancel).is_err());
}
fn sheet(b: &mut Board, layer: LayerId, outline: &[(f64, f64)]) {
    let first = Pt::default();
    zone(b, layer, first, first, net());
    let ring: Vec<Pt> = outline.iter().map(|p| Pt::mm(p.0, p.1)).collect();
    let z = b.zones.values_mut().last().unwrap();
    z.outline = ring.clone();
    z.fill = [(
        layer,
        vec![Poly {
            outer: ring,
            holes: vec![],
        }],
    )]
    .into();
}
fn square_sheet(b: &mut Board, layer: LayerId) {
    sheet(
        b,
        layer,
        &[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)],
    );
}
#[test]
fn a_slot_narrower_than_a_cell_keeps_its_sides_apart() {
    // Wherever the slot falls on the grid.
    let mut drops = Vec::new();
    for k in 0..6 {
        let (x, w) = (50.0 + 0.1 * f64::from(k), 0.3);
        let mut b = board();
        pad(&mut b, 1, "J1", Pt::mm(5.0, 5.0), Pt::mm(4.0, 4.0), net());
        pad(&mut b, 2, "U1", Pt::mm(95.0, 5.0), Pt::mm(4.0, 4.0), net());
        sheet(
            &mut b,
            F_CU,
            &[
                (0.0, 0.0),
                (x, 0.0),
                (x, 98.0),
                (x + w, 98.0),
                (x + w, 0.0),
                (100.0, 0.0),
                (100.0, 100.0),
                (0.0, 100.0),
            ],
        );
        let r = run(&b, &supply(5.0));
        let l = &r.loads[0];
        println!(
            "slot at {x}: {:.2} ± {:.2} mV, cells to {} mm",
            l.drop * 1e3,
            l.error * 1e3,
            r.cell
        );
        // A plain mesh of 0.15 mm, made apart from this program and solved by ngspice, gives 21.04 mV.
        near("slot", l.drop * 1e3, 21.04, 2.5);
        drops.push(l.drop);
        // Two millimetres are left at its end.
        let c = &r.necks[0];
        println!(
            "neck {} mm {} A of {} at {:?}",
            c.width, c.amps, c.limit, c.at
        );
        assert!(
            (1.8..=2.2).contains(&c.width) && c.at.y.to_mm() > 97.0,
            "{c:?}"
        );
        near("current in the neck", c.amps, 5.0, 1.0);
        let f = drop::findings(&r, &supply(5.0));
        assert!(
            f.iter()
                .any(|f| f.code == "pi-current" && f.message.contains("in the copper")),
            "{f:?}"
        );
    }
    let most = drops.iter().copied().fold(0.0, f64::max);
    assert!(drops.iter().all(|d| d / most > 0.97), "{drops:?}");
}
#[test]
fn a_neck_is_judged_by_its_width_at_any_angle() {
    // Two plates joined by 10 mm of 0.3 mm copper.
    let mut b = board();
    pad(&mut b, 1, "J1", Pt::mm(5.0, 20.0), Pt::mm(8.0, 38.0), net());
    pad(
        &mut b,
        2,
        "U1",
        Pt::mm(75.0, 20.0),
        Pt::mm(8.0, 38.0),
        net(),
    );
    let (lo, hi) = (19.85, 20.15);
    let half = [
        (0.0, 0.0),
        (35.0, 0.0),
        (35.0, lo),
        (45.0, lo),
        (45.0, 0.0),
        (80.0, 0.0),
    ];
    let other = [
        (80.0, 40.0),
        (45.0, 40.0),
        (45.0, hi),
        (35.0, hi),
        (35.0, 40.0),
        (0.0, 40.0),
    ];
    sheet(&mut b, F_CU, &[half, other].concat());
    let r = run(&b, &supply(5.0));
    near("neck", r.necks[0].width, 0.3, 1.0);
    near("current", r.necks[0].amps, 5.0, 0.1);
    assert!(matches!(r.necks[0].item, Item::Zone(_)));
    // A strip of 2 mm at 45 degrees.
    let mut b = board();
    pad(&mut b, 1, "J1", Pt::mm(1.0, 1.0), Pt::mm(1.0, 1.0), net());
    pad(&mut b, 2, "U1", Pt::mm(41.0, 41.0), Pt::mm(1.0, 1.0), net());
    let d = 2.0 / 2_f64.sqrt();
    sheet(
        &mut b,
        F_CU,
        &[(d, 0.0), (42.0, 42.0 - d), (42.0 - d, 42.0), (0.0, d)],
    );
    let r = run(&b, &supply(4.0));
    let c = r
        .necks
        .iter()
        .find(|c| (10.0..30.0).contains(&c.at.x.to_mm()))
        .unwrap();
    near("slanted", c.width, 2.0, 1.0);
}
#[test]
fn a_hairpin_keeps_its_length_and_its_current() {
    // The pour on the back makes the cells wide; it is not connected.
    let mut b = board();
    let at = |x: f64, y: f64| Pt::mm(20.0 + x, 20.0 + y);
    pad(&mut b, 1, "J1", at(0.0, 0.0), Pt::mm(0.5, 0.5), net());
    pad(&mut b, 2, "U1", at(0.8, 0.0), Pt::mm(0.5, 0.5), net());
    for (p, q) in [
        ((0.0, 0.0), (0.0, 60.0)),
        ((0.0, 60.0), (0.8, 60.0)),
        ((0.8, 60.0), (0.8, 0.0)),
    ] {
        track(&mut b, F_CU, 0.5, at(p.0, p.1), at(q.0, q.1), net());
    }
    square_sheet(&mut b, B_CU);
    let r = run(&b, &supply(3.0));
    println!(
        "hairpin {} ± {}, cells to {} mm",
        r.loads[0].drop, r.loads[0].error, r.cell
    );
    // Two legs less half a pad each, and the piece between them with its corners.
    near(
        "hairpin",
        r.loads[0].drop * 1e3,
        3.0 * square() * (2.0 * 59.5 + 1.0) / 0.5,
        2.0,
    );
    let long: Vec<_> = r
        .tracks
        .iter()
        .filter(|t| t.item != Item::Track(TrackId(2)))
        .collect();
    assert_eq!(long.len(), 2);
    long.iter().for_each(|t| near("leg", t.amps, 3.0, 0.1));
}
#[test]
fn tracks_side_by_side_carry_their_own_current() {
    let mut b = board();
    pad(&mut b, 1, "J1", Pt::mm(10.0, 20.0), Pt::mm(1.0, 3.0), net());
    pad(&mut b, 2, "U1", Pt::mm(80.0, 20.0), Pt::mm(1.0, 3.0), net());
    for y in [19.6, 20.0, 20.4] {
        track(&mut b, F_CU, 0.2, Pt::mm(10.0, y), Pt::mm(80.0, y), net());
    }
    square_sheet(&mut b, B_CU);
    let r = run(&b, &supply(3.0));
    assert_eq!(r.tracks.len(), 3);
    r.tracks
        .iter()
        .for_each(|t| near("one of three", t.amps, 1.0, 1.0));
    near("three", r.loads[0].drop * 1e3, square() * 69.0 / 0.2, 1.0);
}
#[test]
fn a_load_early_on_a_track_is_not_missed() {
    for (x, end) in [(17.0, 0.01), (100.0, 0.01), (6.5, 0.01)] {
        let mut b = board();
        pad(&mut b, 1, "J1", Pt::mm(5.0, 10.0), Pt::mm(1.0, 1.0), net());
        pad(&mut b, 2, "U1", Pt::mm(x, 13.0), Pt::mm(1.0, 1.0), net());
        pad(
            &mut b,
            3,
            "U2",
            Pt::mm(110.0, 10.0),
            Pt::mm(1.0, 1.0),
            net(),
        );
        track(
            &mut b,
            F_CU,
            0.2,
            Pt::mm(5.0, 10.0),
            Pt::mm(110.0, 10.0),
            net(),
        );
        track(&mut b, F_CU, 1.5, Pt::mm(x, 10.0), Pt::mm(x, 13.0), net());
        square_sheet(&mut b, B_CU);
        let mut set = supply(3.0);
        set.loads.push(Terminal {
            footprint: FootprintId(3),
            pad: "1".into(),
            value: end,
        });
        let r = run(&b, &set);
        let t = r
            .tracks
            .iter()
            .find(|t| t.item == Item::Track(TrackId(1)))
            .unwrap();
        near("up to the branch", t.amps, 3.01, 0.1);
    }
}
#[test]
fn pads_closer_than_a_cell_stay_apart() {
    // Two pads at 0.5 mm with 40 mm of 0.1 mm track between them, beside a large pour.
    let mut b = board();
    pad(&mut b, 1, "J1", Pt::mm(20.0, 20.0), Pt::mm(0.3, 1.0), net());
    pad(&mut b, 2, "U1", Pt::mm(20.5, 20.0), Pt::mm(0.3, 1.0), net());
    for (p, q) in [
        ((20.0, 20.0), (20.0, 40.0)),
        ((20.0, 40.0), (20.5, 40.0)),
        ((20.5, 40.0), (20.5, 20.0)),
    ] {
        track(&mut b, F_CU, 0.1, Pt::mm(p.0, p.1), Pt::mm(q.0, q.1), net());
    }
    square_sheet(&mut b, B_CU);
    let r = run(&b, &supply(1.0));
    near(
        "loop",
        r.loads[0].drop * 1e3,
        square() * (40.5 - 1.0) / 0.1,
        2.0,
    );
    // The four supply pads of a connector on a pour, two of them on top of each other.
    let mut b = board();
    for (id, x) in [(1, 20.0), (3, 20.5), (4, 24.0), (5, 24.1)] {
        pad(&mut b, id, "J1", Pt::mm(x, 20.0), Pt::mm(0.3, 1.0), net());
    }
    pad(&mut b, 2, "U1", Pt::mm(90.0, 90.0), Pt::mm(2.0, 2.0), net());
    square_sheet(&mut b, F_CU);
    let mut set = supply(4.0);
    set.sources.extend([3, 4, 5].map(|id| Terminal {
        footprint: FootprintId(id),
        pad: "1".into(),
        value: 5.0,
    }));
    let r = run(&b, &set);
    println!("{:?}", r.sources);
    near(
        "all sources",
        r.sources.iter().map(|s| s.amps).sum(),
        4.0,
        0.001,
    );
    assert!(r.sources.iter().all(|s| s.amps > 0.3));
    // Pads that touch at different voltages are a short circuit.
    set.sources[3].value = 3.3;
    assert!(
        drop::check(
            &b,
            &set,
            &|f, p| format!("P{}.{p}", f.0),
            &Cancel::default()
        )
        .unwrap_err()
        .contains("touch")
    );
}
#[test]
fn the_limit_is_the_published_fit() {
    // 1 mm of 35 µm copper, 10 °C: 54.25 square mils.
    let i = limit(0.035, 10.0);
    let area = (117.555 * 10_f64.powf(-0.913) + 1.15) * i.powf(0.84 * 10_f64.powf(-0.108) + 1.159);
    near("mil²", area, 54.25, 0.1);
    assert!((1.8..2.3).contains(&i), "{i}");
}

mod signals {
    use super::*;
    use crate::signal::{self, Report};
    fn n(s: &str) -> NetName {
        NetName(s.into())
    }
    fn check(p: &Project, rise: f64) -> Report {
        signal::check(
            p,
            rise,
            None,
            &|f, p| format!("P{}.{p}", f.0),
            &Cancel::default(),
        )
        .unwrap()
    }
    fn project(b: Board) -> Project {
        Project {
            board: Some(b),
            ..Default::default()
        }
    }
    fn line(b: &mut Board, id: u128, net: &str, y: f64, from: f64, to: f64, layer: LayerId) {
        pad(b, id, "A", Pt::mm(from, y), Pt::mm(0.5, 0.5), n(net));
        pad(b, id + 1, "B", Pt::mm(to, y), Pt::mm(0.5, 0.5), n(net));
        track(b, layer, 0.3, Pt::mm(from, y), Pt::mm(to, y), n(net));
    }
    fn plane(b: &mut Board, layer: LayerId, net: &str, from: f64, to: f64) {
        zone(b, layer, Pt::mm(from, -50.0), Pt::mm(to, 50.0), n(net));
    }
    fn codes(r: &Report) -> Vec<&str> {
        r.findings.iter().map(|f| f.code.as_str()).collect()
    }
    /// Four layers: signal, ground, plane, signal.
    fn four() -> Board {
        let layer = |id, kind, um: i64| Layer {
            id: LayerId(id),
            name: String::new(),
            kind,
            thickness: Nm(um * 1000),
            epsilon_r: (kind == LayerKind::Dielectric).then_some(4.5),
        };
        use LayerKind::{Copper, Dielectric};
        Board {
            layers: vec![
                layer(0, Copper, 35),
                layer(100, Dielectric, 200),
                layer(1, Copper, 35),
                layer(101, Dielectric, 1000),
                layer(2, Copper, 35),
                layer(102, Dielectric, 200),
                layer(31, Copper, 35),
            ],
            ..Default::default()
        }
    }
    fn via(b: &mut Board, x: f64, y: f64, net: &str) {
        let v = Via {
            net: Some(n(net)),
            at: Pt::mm(x, y),
            size: Nm::mm(0.6),
            drill: Nm::mm(0.3),
            from: F_CU,
            to: B_CU,
            locked: false,
            finish: Default::default(),
        };
        b.vias.insert(ViaId(b.vias.len() as u128 + 1), v);
    }
    #[test]
    fn delay_of_a_microstrip() {
        let mut b = four();
        line(&mut b, 1, "CLK", 0.0, 0.0, 100.0, F_CU);
        plane(&mut b, LayerId(1), "0", -5.0, 105.0);
        let r = check(&project(b), 1.0);
        let s = &r.nets[0];
        // Schneider's formula for the effective permittivity, another one than the program uses.
        let e = 5.5 / 2.0 + 3.5 / 2.0 * (1.0 + 10.0 * 0.2 / 0.3_f64).powf(-0.5);
        // Its correction for the thickness of the copper.
        let e = e - 3.5 / 4.6 * (0.035 / 0.2) / (0.3 / 0.2_f64).sqrt();
        near("length", s.length, 100.0, 1e-6);
        near("delay", s.delay, 100.0 * e.sqrt() / 0.299_792_458, 2.0);
        assert!(s.long && s.ohms.is_some() && s.no_plane == 0.0, "{s:?}");
        assert!(r.findings.is_empty(), "{:?}", r.findings);
        // The same at a tenth of the speed is no line.
        let mut p = project(four());
        line(p.board.as_mut().unwrap(), 1, "CLK", 0.0, 0.0, 100.0, F_CU);
        plane(p.board.as_mut().unwrap(), LayerId(1), "0", -5.0, 105.0);
        assert!(!check(&p, 10.0).nets[0].long);
    }
    #[test]
    fn a_hole_and_a_split_in_the_plane() {
        let mut b = four();
        line(&mut b, 1, "CLK", 0.0, 0.0, 100.0, F_CU);
        plane(&mut b, LayerId(1), "0", -5.0, 40.0);
        plane(&mut b, LayerId(1), "0", 45.0, 105.0);
        let r = check(&project(b.clone()), 1.0);
        assert_eq!(codes(&r), ["si-no-plane"]);
        assert!((r.nets[0].no_plane - 5.0).abs() < 0.6, "{:?}", r.nets[0]);
        let at = r.findings[0].at.unwrap().x.to_mm();
        assert!((40.0..=45.0).contains(&at), "{at}");
        // Two supplies side by side, without room between them that would count.
        b.zones.clear();
        plane(&mut b, LayerId(1), "3V3", -5.0, 40.0);
        plane(&mut b, LayerId(1), "5V", 40.3, 105.0);
        let r = check(&project(b), 1.0);
        assert_eq!(codes(&r), ["si-split"]);
        assert!(r.findings[0].message.contains("3V3") && r.findings[0].message.contains("5V"));
    }
    #[test]
    fn a_layer_change_needs_a_way_back() {
        let mut b = four();
        pad(&mut b, 1, "A", Pt::mm(0.0, 0.0), Pt::mm(0.5, 0.5), n("CLK"));
        track(
            &mut b,
            F_CU,
            0.3,
            Pt::mm(0.0, 0.0),
            Pt::mm(50.0, 0.0),
            n("CLK"),
        );
        via(&mut b, 50.0, 0.0, "CLK");
        track(
            &mut b,
            B_CU,
            0.3,
            Pt::mm(50.0, 0.0),
            Pt::mm(90.0, 0.0),
            n("CLK"),
        );
        via(&mut b, 90.0, 0.0, "CLK");
        track(
            &mut b,
            F_CU,
            0.3,
            Pt::mm(90.0, 0.0),
            Pt::mm(95.0, 0.0),
            n("CLK"),
        );
        pad(
            &mut b,
            2,
            "B",
            Pt::mm(95.0, 0.0),
            Pt::mm(0.5, 0.5),
            n("CLK"),
        );
        plane(&mut b, LayerId(1), "0", -5.0, 105.0);
        plane(&mut b, LayerId(2), "0", -5.0, 105.0);
        let r = check(&project(b.clone()), 1.0);
        assert_eq!(codes(&r), ["si-return"; 2], "{:?}", r.findings);
        assert_eq!((r.nets[0].vias, r.nets[0].layers), (2, 2));
        assert_eq!(r.findings[0].at, Some(Pt::mm(50.0, 0.0)));
        via(&mut b, 51.0, 1.0, "0");
        via(&mut b, 91.0, 1.0, "0");
        assert!(check(&project(b.clone()), 1.0).findings.is_empty());
        // The other plane is another supply.
        b.zones.retain(|_, z| z.layers == [LayerId(1)]);
        plane(&mut b, LayerId(2), "3V3", -5.0, 105.0);
        let r = check(&project(b), 1.0);
        assert!(
            r.findings[0].message.contains("capacitor"),
            "{:?}",
            r.findings
        );
    }
    #[test]
    fn branches_widths_and_open_pads() {
        let mut b = four();
        line(&mut b, 1, "CLK", 0.0, 0.0, 50.0, F_CU);
        track(
            &mut b,
            F_CU,
            1.5,
            Pt::mm(50.0, 0.0),
            Pt::mm(100.0, 0.0),
            n("CLK"),
        );
        pad(
            &mut b,
            3,
            "C",
            Pt::mm(100.0, 0.0),
            Pt::mm(1.5, 1.5),
            n("CLK"),
        );
        // In the middle of the first track.
        track(
            &mut b,
            F_CU,
            0.3,
            Pt::mm(25.0, 0.0),
            Pt::mm(25.0, 30.0),
            n("CLK"),
        );
        pad(
            &mut b,
            4,
            "D",
            Pt::mm(25.0, 30.0),
            Pt::mm(0.5, 0.5),
            n("CLK"),
        );
        pad(
            &mut b,
            5,
            "E",
            Pt::mm(60.0, 40.0),
            Pt::mm(0.5, 0.5),
            n("CLK"),
        );
        plane(&mut b, LayerId(1), "0", -5.0, 105.0);
        let r = check(&project(b), 0.8);
        let s = &r.nets[0];
        near("path", s.length, 105.0, 0.01);
        near("branch", s.stub, 25.0, 0.01);
        assert_eq!((s.open, s.widths), (1, 2));
        assert_eq!(codes(&r), ["si-impedance", "si-stub"]);
    }
    #[test]
    fn neighbours_pairs_and_skew() {
        let mut b = four();
        line(&mut b, 1, "P", 0.0, 0.0, 100.0, F_CU);
        line(&mut b, 3, "N", 0.45, 0.0, 60.0, F_CU);
        plane(&mut b, LayerId(1), "0", -5.0, 105.0);
        let mut p = project(b);
        let r = check(&p, 1.0);
        assert_eq!(codes(&r), ["si-crosstalk"]);
        let c = r.nets[0].crosstalk.as_ref().unwrap();
        // 60 mm take longer than half the rise time only together with the way back.
        let k = 1.0 / (1.0 + (0.45_f64 / 0.2175).powi(2));
        near(
            "noise",
            c.percent,
            100.0 * k * (2.0 * 60.0 * r.nets[0].delay / 100.0 / 1000.0).min(1.0),
            0.1,
        );
        near("side by side", c.length, 60.0, 0.01);
        let rule = Rule {
            name: "USB".into(),
            scope: Scope::Pair(n("P"), n("N")),
            limits: Limits {
                pair_gap: Some(Nm::mm(0.15)),
                ..Default::default()
            },
        };
        p.rules.insert(RuleId(1), rule);
        let r = check(&p, 1.0);
        assert_eq!(codes(&r), ["si-skew"]);
        let g = &r.groups[0];
        assert!(
            g.pair && g.slowest == "P" && g.ohms.is_some_and(|z| (60.0..120.0).contains(&z)),
            "{g:?}"
        );
        near("skew", g.skew, 0.4 * r.nets[0].delay, 0.1);
    }
    #[test]
    fn supplies_are_told_by_their_names() {
        let mut b = four();
        for (i, net) in ["3V3", "+12V", "VCC_IO", "V", "3V3_EN", "SV1", "/cpu/1V8"]
            .into_iter()
            .enumerate()
        {
            line(
                &mut b,
                2 * i as u128 + 1,
                net,
                5.0 * i as f64,
                0.0,
                10.0,
                F_CU,
            );
        }
        let r = check(&project(b), 1.0);
        let mut left: Vec<_> = r.nets.iter().map(|s| s.net.as_str()).collect();
        left.sort_unstable();
        assert_eq!(left, ["3V3_EN", "SV1", "V"]);
    }
    #[test]
    #[ignore = "timing"]
    fn time_with_20000_tracks() {
        let mut b = four();
        plane(&mut b, LayerId(1), "0", -5.0, 205.0);
        plane(&mut b, LayerId(2), "0", -5.0, 205.0);
        for i in 0..1000 {
            let (x, y) = (f64::from(i % 10) * 20.0, f64::from(i / 10) - 50.0);
            let net = format!("N{i}");
            pad(
                &mut b,
                2 * i as u128 + 1,
                "A",
                Pt::mm(x, y),
                Pt::mm(0.3, 0.3),
                n(&net),
            );
            pad(
                &mut b,
                2 * i as u128 + 2,
                "B",
                Pt::mm(x + 18.0, y),
                Pt::mm(0.3, 0.3),
                n(&net),
            );
            for k in 0..20 {
                let at = |k: i32| Pt::mm(x + 0.9 * f64::from(k), y + 0.2 * f64::from(k % 2));
                track(&mut b, F_CU, 0.2, at(k), at(k + 1), n(&net));
            }
        }
        // The same number of tracks on one supply net.
        let mut one = board();
        pad(&mut one, 1, "J1", Pt::mm(0.0, 0.0), Pt::mm(1.0, 1.0), net());
        pad(
            &mut one,
            2,
            "U1",
            Pt::mm(199.0, 100.0),
            Pt::mm(1.0, 1.0),
            net(),
        );
        zone(
            &mut one,
            F_CU,
            Pt::mm(-1.0, -1.0),
            Pt::mm(200.0, 101.0),
            net(),
        );
        for i in 0..20_000 {
            let at = Pt::mm(f64::from(i % 200), f64::from(i / 200));
            track(&mut one, B_CU, 0.3, at, at + Pt::mm(1.0, 0.0), net());
            if i % 20 == 0 {
                let v = Via {
                    net: Some(net()),
                    at,
                    size: Nm::mm(0.6),
                    drill: Nm::mm(0.3),
                    from: F_CU,
                    to: B_CU,
                    locked: false,
                    finish: Default::default(),
                };
                one.vias.insert(ViaId(i as u128 + 1), v);
            }
        }
        let p = project(b);
        let t = std::time::Instant::now();
        let r = check(&p, 0.2);
        println!(
            "signals: {:?}, {} nets, {} findings",
            t.elapsed(),
            r.nets.len(),
            r.findings.len()
        );
        let t = std::time::Instant::now();
        let r = run(&one, &supply(3.0));
        println!(
            "drop: {:?}, {} cells of {} mm, {} tracks",
            t.elapsed(),
            r.cells,
            r.cell,
            r.tracks.len()
        );
    }
}
