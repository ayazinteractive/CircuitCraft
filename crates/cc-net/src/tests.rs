use super::*;

fn wire(p: &[(i64, i64)]) -> Wire {
    Wire {
        path: p.iter().map(|&(x, y)| Pt::new(x, y)).collect(),
        from: None,
        to: None,
        net_name: None,
    }
}
fn sheet(wires: Vec<Wire>, junctions: Vec<Pt>) -> Project {
    let mut p = Project::default();
    let wires = wires
        .into_iter()
        .enumerate()
        .map(|(i, w)| (WireId(i as u128), w))
        .collect();
    p.sheets.insert(
        SheetId(1),
        Sheet {
            wires,
            junctions,
            ..Sheet::default()
        },
    );
    p
}
#[test]
fn crossing_tee_junction() {
    let cross = || vec![wire(&[(0, 5), (10, 5)]), wire(&[(5, 0), (5, 10)])];
    assert_eq!(extract(&sheet(cross(), vec![])).0.len(), 2);
    assert_eq!(extract(&sheet(cross(), vec![Pt::new(5, 5)])).0.len(), 1);
    let tee = vec![wire(&[(0, 5), (10, 5)]), wire(&[(5, 5), (5, 10)])];
    assert_eq!(extract(&sheet(tee, vec![])).0.len(), 1);
}
#[test]
fn names_join_and_conflict() {
    let mut w = vec![wire(&[(0, 0), (1, 0)]), wire(&[(0, 9), (1, 9)])];
    w[0].net_name = Some("A".into());
    w[1].net_name = Some("A".into());
    let (n, f) = extract(&sheet(w.clone(), vec![]));
    assert_eq!((n.len(), n[0].name.0.as_str(), f.len()), (1, "A", 0));
    w[1] = wire(&[(1, 0), (2, 0)]);
    w[1].net_name = Some("B".into());
    assert_eq!(
        extract(&sheet(w, vec![])).1[0].code,
        "conflicting-net-names"
    );
}

fn resistors() -> Project {
    let pin = |n: &str, x| Pin {
        unit: 0,
        hidden: false,
        number: n.into(),
        name: n.into(),
        at: Pt::new(x, 0),
        dir: Angle(0),
        kind: PinKind::Passive,
    };
    let pad = |n: &str, x| Pad {
        margin: Default::default(),
        number: n.into(),
        at: Pt::new(x, 0),
        rot: Angle(0),
        size: Pt::new(1_000_000, 1_000_000),
        shape: PadShape::Rect,
        drill: None,
        layers: vec![F_CU, F_MASK],
    };
    let mut p = sheet(vec![wire(&[(10, 0), (20, 0)])], vec![]);
    p.parts.insert(
        PartId(1),
        Part {
            pins: vec![pin("1", 0), pin("2", 10)],
            footprint: Some(Footprint {
                pads: vec![pad("1", 0), pad("2", 2_000_000)],
                ..Footprint::default()
            }),
            spice: Some(SpiceModel {
                element: 'R',
                nodes: vec!["1".into(), "2".into()],
                card: None,
            }),
            ..Part::default()
        },
    );
    if let Some(s) = p.sheets.get_mut(&SheetId(1)) {
        for i in 0..2 {
            s.symbols.insert(
                SymbolId(i),
                Symbol {
                    unit: 0,
                    part: PartId(1),
                    designator: "R1".into(),
                    at: Pt::new(i as i64 * 20, 0),
                    rot: Angle(0),
                    mirror: false,
                    fields: BTreeMap::new(),
                    spice_override: None,
                },
            );
        }
    }
    p
}
#[test]
fn erc_codes() {
    let f = erc(&resistors());
    let n = |c: &str| f.iter().filter(|f| f.code == c).count();
    assert_eq!(n("no-ground"), 1);
    assert_eq!(n("floating-pin"), 2);
    assert_eq!(n("duplicate-designator"), 1);
    assert_eq!(n("missing-value"), 2);
}
#[test]
fn board_sync_and_ratsnest() {
    let mut p = resistors();
    assert_eq!(update_board(&mut p).len(), 3);
    assert!(update_board(&mut p).is_empty());
    let b = p.board.as_mut().unwrap();
    let rats = ratsnest(b);
    assert_eq!(rats.len(), 1);
    let (net, a, z) = rats[0].clone();
    let track = |layer| Track {
        net: Some(net.clone()),
        layer,
        width: Nm(200_000),
        seg: Seg::Line { a, b: z },
        locked: false,
    };
    b.tracks.insert(TrackId(1), track(B_CU));
    assert!(
        !ratsnest(b).is_empty(),
        "an SMD pad does not touch the bottom layer"
    );
    for (i, at) in [a, z].into_iter().enumerate() {
        b.vias.insert(
            ViaId(i as u128),
            Via {
                net: Some(net.clone()),
                at,
                size: Nm(600_000),
                drill: Nm(300_000),
                from: F_CU,
                to: B_CU,
                locked: false,
                finish: Default::default(),
            },
        );
    }
    assert!(ratsnest(b).is_empty(), "a via joins the layers");
    p.sheets
        .get_mut(&SheetId(1))
        .unwrap()
        .symbols
        .remove(&SymbolId(1));
    assert!(update_board(&mut p).iter().any(|l| l.contains("removed")));
    assert_eq!(p.board.unwrap().footprints.len(), 1);
}

/// When automatic names swap, tracks, vias, zones and classes stay on the right net.
#[test]
fn copper_follows_renamed_nets() {
    let mut p = samples::divider();
    let name = |s: &str| NetName(s.into());
    let route = |b: &Board, n: &str| {
        let (net, a, z) = ratsnest(b).into_iter().find(|r| r.0.0 == n).unwrap();
        Track {
            net: Some(net),
            layer: F_CU,
            width: Nm(200_000),
            seg: Seg::Line { a, b: z },
            locked: false,
        }
    };
    let b = p.board.as_mut().unwrap();
    let (i, o) = (route(b, "in"), route(b, "out"));
    b.tracks.insert(TrackId(1), i);
    b.tracks.insert(TrackId(2), o);
    p.classes.insert(
        ClassId(1),
        NetClass {
            soft_width: false,
            soft_via: false,

            name: "x".into(),
            nets: vec![name("in")],
            limits: Limits::default(),
            vias: Default::default(),
        },
    );
    for w in p.sheets.values_mut().flat_map(|s| s.wires.values_mut()) {
        w.net_name = match w.net_name.as_deref() {
            Some("in") => Some("out".into()),
            Some("out") => Some("in".into()),
            _ => w.net_name.clone(),
        };
    }
    update_board(&mut p);
    let b = p.board.as_ref().unwrap();
    assert_eq!(b.tracks[&TrackId(1)].net, Some(name("out")));
    assert_eq!(b.tracks[&TrackId(2)].net, Some(name("in")));
    assert_eq!(p.classes[&ClassId(1)].nets, [name("out")]);
    assert!(update_board(&mut p).is_empty());
}

fn label(path: &[(i64, i64)], name: &str) -> Wire {
    let mut w = wire(path);
    w.net_name = Some(name.into());
    w
}
fn add_sheet(p: &mut Project, id: u128, name: &str, wires: Vec<Wire>) {
    let mut s = sheet(wires, vec![]).sheets.remove(&SheetId(1)).unwrap();
    s.name = name.into();
    p.sheets.insert(SheetId(id), s);
}
fn child(p: &mut Project, parent: u128, id: u128, ports: &[(&str, (i64, i64))]) {
    let ports = ports
        .iter()
        .map(|(n, (x, y))| (n.to_string(), Pt::new(*x, *y)))
        .collect();
    p.sheets
        .get_mut(&SheetId(parent))
        .unwrap()
        .children
        .push(SheetRef {
            repeat: 0,
            channel: None,
            sheet: SheetId(id),
            at: Pt::default(),
            size: Pt::new(100, 100),
            ports,
        });
}
fn names(p: &Project) -> Vec<String> {
    let mut n: Vec<_> = extract(p).0.into_iter().map(|n| n.name.0).collect();
    n.sort();
    n
}
fn codes(p: &Project) -> Vec<String> {
    extract(p).1.into_iter().map(|f| f.code).collect()
}

#[test]
fn hierarchy_joins_ports_and_keeps_labels_local() {
    let mut p = Project {
        root: SheetId(1),
        ..Project::default()
    };
    // Root: "in" with a T contact at the port of Amp, an unnamed wire between Amp.out and Filter.in.
    add_sheet(
        &mut p,
        1,
        "Main",
        vec![label(&[(0, 0), (0, 10)], "in"), wire(&[(50, 0), (60, 0)])],
    );
    let amp = vec![
        label(&[(0, 0), (1, 0)], "a"),
        label(&[(0, 5), (1, 5)], "out"),
        label(&[(0, 9), (1, 9)], "x"),
    ];
    add_sheet(&mut p, 2, "Amp", amp);
    let filter = vec![
        label(&[(0, 0), (1, 0)], "in"),
        label(&[(0, 9), (1, 9)], "x"),
    ];
    add_sheet(&mut p, 3, "Filter", filter);
    add_sheet(
        &mut p,
        4,
        "Stage",
        vec![label(&[(0, 0), (1, 0)], "q"), label(&[(3, 0), (4, 0)], "0")],
    );
    child(&mut p, 1, 2, &[("a", (0, 5)), ("out", (50, 0))]);
    child(&mut p, 1, 3, &[("in", (60, 0))]);
    child(&mut p, 2, 4, &[("q", (1, 0))]);
    assert_eq!(names(&p), ["0", "Amp/out", "Amp/x", "Filter/x", "in"]);
    assert!(codes(&p).is_empty(), "{:?}", codes(&p));
    let nets = extract(&p).0;
    let count = |n: &str| nets.iter().find(|x| x.name.0 == n).unwrap().wires.len();
    assert_eq!((count("in"), count("Amp/out")), (3, 3));

    // Ports that sit on each other connect without a wire.
    p.sheets
        .get_mut(&SheetId(1))
        .unwrap()
        .wires
        .remove(&WireId(1));
    p.sheets.get_mut(&SheetId(1)).unwrap().children[1].ports[0].1 = Pt::new(50, 0);
    assert_eq!(names(&p), ["0", "Amp/out", "Amp/x", "Filter/x", "in"]);
}
#[test]
fn sheet_names_stay_unique() {
    let mut p = Project {
        root: SheetId(1),
        ..Project::default()
    };
    add_sheet(
        &mut p,
        1,
        "Main",
        vec![
            label(&[(0, 0), (1, 0)], "Amp/x"),
            label(&[(5, 0), (6, 0)], "x"),
        ],
    );
    for id in [2, 3] {
        add_sheet(
            &mut p,
            id,
            if id == 2 { "Amp" } else { "amp" },
            vec![label(&[(0, 0), (1, 0)], "x")],
        );
        child(&mut p, 1, id, &[]);
    }
    assert_eq!(names(&p), ["Amp/x", "Amp/x_2", "amp_2/x", "x"]);
}
#[test]
fn power_is_global_across_sheets() {
    let part = samples::parts()
        .into_iter()
        .find(|x| x.name == "VCC")
        .unwrap();
    let mut p = Project {
        root: SheetId(1),
        ..Project::default()
    };
    p.parts.insert(PartId(1), part);
    add_sheet(&mut p, 1, "Main", vec![wire(&[(0, 0), (9, 0)])]);
    add_sheet(&mut p, 2, "Amp", vec![label(&[(0, 0), (9, 0)], "supply")]);
    child(&mut p, 1, 2, &[]);
    for id in [1, 2] {
        let symbol = Symbol {
            unit: 0,
            part: PartId(1),
            designator: "#PWR".into(),
            at: Pt::default(),
            rot: Angle(0),
            mirror: false,
            fields: BTreeMap::new(),
            spice_override: None,
        };
        let s = p.sheets.get_mut(&SheetId(id)).unwrap();
        s.symbols.insert(SymbolId(id), symbol);
    }
    assert_eq!(names(&p), ["VCC"]);
}
#[test]
fn broken_hierarchy_is_reported() {
    let mut p = Project {
        root: SheetId(1),
        ..Project::default()
    };
    add_sheet(&mut p, 1, "Main", vec![]);
    add_sheet(&mut p, 2, "A", vec![label(&[(0, 0), (1, 0)], "x")]);
    add_sheet(&mut p, 3, "B", vec![label(&[(0, 0), (1, 0)], "x")]);
    add_sheet(&mut p, 4, "Orphan", vec![label(&[(0, 0), (1, 0)], "x")]);
    // A and B hold only each other, nothing reaches them from the root.
    child(&mut p, 2, 3, &[]);
    child(&mut p, 3, 2, &[]);
    child(&mut p, 1, 99, &[("p", (0, 0))]);
    let mut c = codes(&p);
    c.sort();
    assert_eq!(c, ["missing-sheet", "sheet-cycle"]);
    assert_eq!(names(&p), ["A/x", "B/x", "Orphan/x"]);

    child(&mut p, 1, 1, &[]);
    child(&mut p, 1, 4, &[("x", (7, 7)), ("nope", (8, 8))]);
    child(&mut p, 1, 4, &[("x", (9, 9))]);
    p.sheets.get_mut(&SheetId(1)).unwrap().no_connects = vec![Pt::new(8, 8)];
    let mut c = codes(&p);
    c.sort();
    let want = [
        "missing-sheet",
        "port-without-label",
        "sheet-cycle",
        "sheet-cycle",
        "sheet-reused",
        "unconnected-port",
    ];
    assert_eq!(c, want);
}

/// One wire holds a pin of every given kind; `prefix` "C" makes the part a capacitor, "#PWR" a power port.
fn matrix(pins: &[(&str, PinKind)]) -> Vec<String> {
    let mut p = sheet(vec![label(&[(0, 0), (0, 100)], "n")], vec![]);
    for (i, (prefix, kind)) in pins.iter().enumerate() {
        let id = i as u128;
        let pin = Pin {
            unit: 0,
            hidden: false,
            number: "1".into(),
            name: "n".into(),
            at: Pt::default(),
            dir: Angle(0),
            kind: *kind,
        };
        let part = Part {
            name: "n".into(),
            prefix: prefix.to_string(),
            pins: vec![pin],
            ..Part::default()
        };
        p.parts.insert(PartId(id), part);
        let symbol = Symbol {
            unit: 0,
            part: PartId(id),
            designator: format!("{prefix}{i}"),
            at: Pt::new(0, i as i64),
            rot: Angle(0),
            mirror: false,
            fields: BTreeMap::new(),
            spice_override: None,
        };
        let s = p.sheets.get_mut(&SheetId(1)).unwrap();
        s.symbols.insert(SymbolId(id), symbol);
    }
    let f = erc(&p).into_iter().map(|f| f.code);
    f.filter(|c| c != "no-ground").collect()
}
#[test]
fn pin_type_matrix() {
    use PinKind::*;
    let none: [&str; 0] = [];
    assert_eq!(matrix(&[("U", Output), ("U", Output)]), ["output-conflict"]);
    assert_eq!(
        matrix(&[("U", Output), ("U", PowerOut)]),
        ["output-conflict"]
    );
    assert_eq!(matrix(&[("U", OpenCollector), ("U", OpenCollector)]), none);
    assert_eq!(matrix(&[("U", Input), ("U", Input)]), ["undriven-input"]);
    assert_eq!(matrix(&[("U", Input), ("U", Output)]), none);
    assert_eq!(matrix(&[("U", Input), ("R", Passive)]), none);
    assert_eq!(matrix(&[("U", Input), ("#PWR", PowerIn)]), none);
    assert_eq!(
        matrix(&[("U", PowerIn), ("#PWR", PowerIn)]),
        ["unpowered-pin"]
    );
    assert_eq!(matrix(&[("U", PowerIn), ("C", Passive)]), ["unpowered-pin"]);
    assert_eq!(matrix(&[("U", PowerIn), ("J", Passive)]), none);
    assert_eq!(matrix(&[("U", PowerIn), ("U", PowerOut)]), none);
    assert_eq!(matrix(&[("R", Passive), ("C", Passive)]), none);
    assert_eq!(erc(&samples::divider()), []);
}

/// Small deterministic generator; the tests need no real randomness.
fn random(seed: &mut u64, below: u64) -> i64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    ((*seed >> 33) % below) as i64
}
fn random_board(seed: &mut u64, n: u128, size: u64, length: u64) -> Board {
    let mut b = Board::default();
    for i in 0..n {
        let a = Pt::new(random(seed, size), random(seed, size));
        let d = Pt::new(random(seed, length), random(seed, length));
        let track = Track {
            net: Some(NetName("n".into())),
            layer: if i % 3 == 0 { B_CU } else { F_CU },
            width: Nm(4),
            seg: Seg::Line { a, b: a + d },
            locked: false,
        };
        b.tracks.insert(TrackId(i), track);
    }
    b
}
/// The sweep must give the same edges as comparing every pair.
#[test]
fn ratsnest_matches_brute_force() {
    let mut seed = 1;
    for round in 0..200 {
        let b = random_board(&mut seed, 2 + round % 40, 300, 40);
        let t: Vec<_> = b
            .tracks
            .values()
            .map(|t| match t.seg {
                Seg::Line { a, b } => (t.layer, a, b),
                Seg::Arc { .. } => unreachable!(),
            })
            .collect();
        let mut dsu = Dsu::new(t.len());
        let mut edges = Vec::new();
        for i in 0..t.len() {
            for j in 0..i {
                if t[i].0 == t[j].0 && cc_geom::dist_seg_seg(t[i].1, t[i].2, t[j].1, t[j].2) <= 4.0
                {
                    dsu.union(i, j);
                }
                for p in [t[i].1, t[i].2] {
                    for q in [t[j].1, t[j].2] {
                        edges.push((cc_geom::dist(p, q), i, j));
                    }
                }
            }
        }
        edges.sort_by(|a, b| a.0.total_cmp(&b.0));
        let want: Vec<f64> = edges
            .into_iter()
            .filter(|e| dsu.union(e.1, e.2))
            .map(|e| e.0)
            .collect();
        let got: Vec<f64> = ratsnest(&b)
            .iter()
            .map(|r| cc_geom::dist(r.1, r.2))
            .collect();
        assert_eq!(got, want);
    }
}

/// `cargo test -p cc-net --release -- --ignored --nocapture`
#[test]
#[ignore = "measurement, meaningful only in release"]
fn speed() {
    let time = |what: &str, f: &mut dyn FnMut() -> usize| {
        let mut best = f64::MAX;
        let mut n = 0;
        for _ in 0..5 {
            let t = std::time::Instant::now();
            n = f();
            best = best.min(t.elapsed().as_secs_f64() * 1e3);
        }
        println!("{what}: {best:.2} ms ({n})");
        best
    };
    let base = samples::divider();
    let mut p = base.clone();
    for i in 1..60u128 {
        let at = Pt::mm(100.0 * (i % 8) as f64, 100.0 * (i / 8) as f64);
        let s = p.sheets.get_mut(&base.root).unwrap();
        for (id, x) in &base.sheets[&base.root].symbols {
            let x = Symbol {
                at: x.at + at,
                ..x.clone()
            };
            s.symbols.insert(SymbolId(id.0 + 100 * i), x);
        }
        for (id, w) in &base.sheets[&base.root].wires {
            let path = w.path.iter().map(|q| *q + at).collect();
            let net_name = w.net_name.as_ref().map(|n| format!("{n}{i}"));
            s.wires.insert(
                WireId(id.0 + 100 * i),
                Wire {
                    path,
                    net_name,
                    ..w.clone()
                },
            );
        }
    }
    let extract_ms = time("extract, 300 parts", &mut || extract(&p).0.len());
    let mut seed = 1;
    for (what, length) in [("short tracks", 300_000), ("long tracks", 5_000_000)] {
        let b = random_board(&mut seed, 20_000, 100_000_000, length);
        time(&format!("ratsnest, 20000 {what} on one net"), &mut || {
            ratsnest(&b).len()
        });
    }
    // Two routed halves far apart: the hardest case for the nearest-anchor search.
    for (what, dx, dy) in [("side by side", 50_000_000, 0), ("stacked", 0, 50_000_000)] {
        let mut b = Board::default();
        for i in 0..20_000i64 {
            let half = i / 10_000;
            let a = Pt::new(i % 10_000 * 1000 + half * dx, half * dy);
            let track = Track {
                net: Some(NetName("n".into())),
                layer: F_CU,
                width: Nm(4),
                seg: Seg::Line {
                    a,
                    b: a + Pt::new(1000, 0),
                },
                locked: false,
            };
            b.tracks.insert(TrackId(i as u128), track);
        }
        time(&format!("ratsnest, two halves {what}"), &mut || {
            ratsnest(&b).len()
        });
    }
    assert!(extract_ms < 5.0);
}

#[test]
fn edited_pads_reach_the_board_under_the_same_footprint_name() {
    let mut p = samples::divider();
    update_board(&mut p);
    for q in p.parts.values_mut().filter_map(|q| q.footprint.as_mut()) {
        q.pads[0].size.x = Nm(1_234_000);
    }
    assert!(
        update_board(&mut p)
            .iter()
            .any(|l| l.contains("was updated"))
    );
    let b = p.board.as_ref().unwrap();
    assert!(
        b.footprints
            .values()
            .all(|f| f.footprint.pads[0].size.x == Nm(1_234_000))
    );
    assert!(update_board(&mut p).is_empty());
}

#[test]
fn sheet_findings_point_at_the_sheet() {
    let mut p = samples::divider();
    let (root, child) = (p.root, SheetId(77));
    p.sheets.insert(
        child,
        Sheet {
            name: "Amp".into(),
            ..Default::default()
        },
    );
    let c = SheetRef {
        repeat: 0,
        channel: None,
        sheet: child,
        at: Pt::mm(200.0, 0.0),
        size: Pt::mm(20.0, 20.0),
        ports: vec![("in".into(), Pt::mm(200.0, 5.0))],
    };
    p.sheets.get_mut(&root).unwrap().children.push(c);
    let f = erc(&p);
    let on = |code: &str| f.iter().find(|f| f.code == code).unwrap().subjects.clone();
    assert_eq!(on("port-without-label"), [Item::Sheet(root, child)]);
    assert_eq!(on("unconnected-port"), [Item::Sheet(root, child)]);
}

fn bus(name: &str) -> String {
    bus_members(&Harnesses::new(), name).map_or("-".into(), |m| m.join(" "))
}
#[test]
fn bus_names() {
    assert_eq!(bus("D[0..3]"), "D0 D1 D2 D3");
    assert_eq!(bus(" D[2..0]_N "), "D2_N D1_N D0_N");
    assert_eq!(bus("{SDA SCL, D[0..1] SDA}"), "SDA SCL D0 D1");
    for plain in ["D3", "D[3]", "~{RST}", "A..B", ""] {
        assert_eq!(
            (
                bus(plain).as_str(),
                super::bus::fault(&Harnesses::new(), plain)
            ),
            ("-", None)
        );
    }
    let long = "D[0..4294967295]";
    for bad in [
        "D[0..x]",
        "[0..3]",
        "D[00..07]",
        "D[0..1][0..1]",
        "{A",
        "{}",
        "{{A}}",
        long,
    ] {
        assert_eq!(bus(bad), "-", "{bad}");
        assert!(super::bus::fault(&Harnesses::new(), bad).is_some(), "{bad}");
    }
    assert_eq!(
        bus_members(&Harnesses::new(), "D[0..255]").unwrap().len(),
        256
    );
    assert!(bus_members(&Harnesses::new(), "D[0..256]").is_none());
    let p = sheet(vec![label(&[(0, 0), (9, 0)], "D[0..x]")], vec![]);
    assert_eq!(
        (names(&p), codes(&p)),
        (vec!["D[0..x]".to_string()], vec!["bus-name".to_string()])
    );
}
#[test]
fn a_bus_groups_members_and_shorts_nothing() {
    // Named on the wire that touches, and on the next one; both ends on the bus, one in the middle of it.
    let wires = vec![
        label(&[(0, 0), (100, 0)], "D[0..7]"),
        label(&[(10, 0), (10, 20)], "D1"),
        wire(&[(20, 0), (20, 20)]),
        label(&[(20, 20), (30, 20)], "D2"),
        label(&[(100, 0), (100, 50)], "D[0..3]"),
        label(&[(0, 90), (9, 90)], "D2"),
    ];
    let p = sheet(wires, vec![]);
    let (nets, findings) = extract(&p);
    assert_eq!(findings, []);
    let wires = |n: &str| nets.iter().find(|x| x.name.0 == n).unwrap().wires.len();
    assert_eq!(names(&p), ["D1", "D2", "D[0..3]", "D[0..7]"]);
    assert_eq!((wires("D1"), wires("D2"), wires("D[0..7]")), (1, 3, 1));
    // A crossing is no contact, a junction on it is.
    let cross = vec![
        label(&[(0, 5), (10, 5)], "D[0..7]"),
        wire(&[(5, 0), (5, 10)]),
    ];
    assert!(codes(&sheet(cross.clone(), vec![])).is_empty());
    assert_eq!(codes(&sheet(cross, vec![Pt::new(5, 5)])), ["bus-plain-net"]);
}
#[test]
fn wrong_bus_connections_are_reported_and_not_made() {
    let with = |w: Wire| sheet(vec![label(&[(0, 0), (100, 0)], "D[0..7]"), w], vec![]);
    let one = |p: &Project| {
        let f = extract(p).1;
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].severity, Severity::Error);
        (f[0].code.clone(), f[0].at.unwrap(), f[0].subjects.len())
    };
    let missing = with(label(&[(10, 0), (10, 9)], "D9"));
    assert_eq!(
        one(&missing),
        ("bus-member-missing".into(), Pt::new(10, 0), 2)
    );
    let plain = with(wire(&[(10, 0), (10, 9)]));
    assert_eq!(one(&plain), ("bus-plain-net".into(), Pt::new(10, 0), 2));
    // The bus ends in the middle of the wire.
    let tee = with(wire(&[(100, -5), (100, 5)]));
    assert_eq!(one(&tee), ("bus-plain-net".into(), Pt::new(100, 0), 2));
    let other = with(label(&[(100, 0), (100, 9)], "D[6..9]"));
    assert_eq!(one(&other).0, "bus-member-missing");
    assert!(
        [missing, plain, tee, other]
            .iter()
            .all(|p| extract(p).0.len() == 2)
    );
    // A bare pin on a bus.
    let mut p = resistors();
    p.sheets.get_mut(&SheetId(1)).unwrap().wires =
        [(WireId(0), label(&[(10, 0), (20, 0)], "D[0..1]"))].into();
    let f = erc(&p);
    assert_eq!(f.iter().filter(|f| f.code == "bus-plain-net").count(), 2);
    assert!(extract(&p).0.iter().all(|n| n.pins.len() < 2));
}
#[test]
fn buses_pass_through_sheet_ports() {
    let mut p = sheet(vec![label(&[(0, 0), (50, 0)], "D[0..3]")], vec![]);
    p.root = SheetId(1);
    let taps = |name: &str| {
        vec![
            label(&[(0, 0), (9, 0)], &format!("{name}[0..3]")),
            label(&[(0, 5), (9, 5)], &format!("{name}2")),
        ]
    };
    add_sheet(&mut p, 2, "Cpu", taps("D"));
    add_sheet(&mut p, 3, "Ram", taps("A"));
    // The same members by name, others in order, and a single member on the bus.
    child(&mut p, 1, 2, &[("D[3..0]", (0, 0))]);
    child(&mut p, 1, 3, &[("A[0..3]", (50, 0))]);
    add_sheet(&mut p, 4, "Led", vec![label(&[(0, 0), (9, 0)], "D2")]);
    child(&mut p, 1, 4, &[("D2", (20, 0))]);
    let (nets, findings) = extract(&p);
    assert_eq!(findings, []);
    let d2 = nets.iter().find(|n| n.name.0 == "D2").unwrap();
    let on: Vec<u128> = d2.wires.iter().map(|w| w.0.0).collect();
    assert_eq!(on, [2, 3, 4]);

    let ports = |p: &mut Project, i: usize| {
        let s = p.sheets.get_mut(&SheetId(1)).unwrap();
        std::mem::replace(&mut s.children[1].ports[0].0, format!("A[0..{i}]"))
    };
    ports(&mut p, 2);
    assert_eq!(codes(&p), ["bus-width"]);
    ports(&mut p, 5);
    assert_eq!(codes(&p), ["bus-width", "bus-member-missing"]);
    p.sheets.get_mut(&SheetId(1)).unwrap().children[1].ports[0] =
        ("X[0..3]".into(), Pt::new(70, 70));
    assert_eq!(codes(&p), ["port-without-label", "unconnected-port"]);
}
#[test]
fn many_buses_stay_fast() {
    let mut wires = Vec::new();
    for i in 0..300 {
        wires.push(label(
            &[(0, i * 1000), (100_000, i * 1000)],
            &format!("B{i}_[0..31]"),
        ));
        for k in 0..32 {
            let x = 1000 * (k + 1);
            wires.push(label(
                &[(x, i * 1000), (x, i * 1000 + 500)],
                &format!("B{i}_{k}"),
            ));
        }
    }
    let p = sheet(wires, vec![]);
    let start = std::time::Instant::now();
    let (nets, findings) = extract(&p);
    println!(
        "extract, 300 buses of 32 with 9600 taps: {:?}",
        start.elapsed()
    );
    assert_eq!((nets.len(), findings.len()), (300 * 33, 0));
    assert!(start.elapsed().as_secs() < 5);
}

#[test]
fn ratsnest_follows_the_real_copper() {
    let pad = |shape, size: Pt| Pad {
        shape,
        size,
        ..samples::divider()
            .board
            .unwrap()
            .footprints
            .values()
            .next()
            .unwrap()
            .footprint
            .pads[0]
            .clone()
    };
    let open = |pad: Pad, at: Pt, seg: Seg| {
        let mut b = samples::divider().board.unwrap();
        let (k, mut f) = b.footprints.pop_first().unwrap();
        (f.at, f.rot, f.back) = (at, Default::default(), false);
        let net = NetName("x".into());
        f.nets = [(pad.number.clone(), net.clone())].into();
        f.footprint.pads = vec![Pad {
            at: Pt::default(),
            rot: Default::default(),
            drill: None,
            layers: vec![F_CU],
            ..pad
        }];
        b.footprints = [(k, f)].into();
        b.tracks = [(
            TrackId(1),
            Track {
                seg,
                width: Nm::mm(0.2),
                layer: F_CU,
                net: Some(net),
                locked: false,
            },
        )]
        .into();
        (b.vias, b.zones) = Default::default();
        ratsnest(&b).len()
    };
    // The track ends in the notch of an L, then on its copper.
    let l = [
        (-2.0, -2.0),
        (2.0, -2.0),
        (2.0, -1.0),
        (-1.0, -1.0),
        (-1.0, 2.0),
        (-2.0, 2.0),
    ];
    let l = PadShape::Polygon(l.map(|c| Pt::mm(c.0, c.1)).to_vec());
    let line = |x, y| Seg::Line {
        a: Pt::mm(x, y),
        b: Pt::mm(30.0, 30.0),
    };
    let at = Pt::mm(10.0, 10.0);
    assert_eq!(
        open(pad(l.clone(), Pt::mm(4.0, 4.0)), at, line(11.0, 11.0)),
        1
    );
    assert_eq!(open(pad(l, Pt::mm(4.0, 4.0)), at, line(8.5, 11.0)), 0);
    // The corner of a rectangle is copper, the corner of an oval is not.
    let corner = line(10.95, 10.45);
    assert_eq!(
        open(pad(PadShape::Rect, Pt::mm(2.0, 1.0)), at, corner.clone()),
        0
    );
    assert_eq!(
        open(pad(PadShape::Oval, Pt::mm(2.0, 1.0)), at, line(11.1, 10.6)),
        1
    );
    // The pad lies under the chord of the arc, not under the arc.
    let arc = Seg::Arc {
        a: Pt::mm(10.0, 15.0),
        mid: Pt::mm(15.0, 10.0),
        b: Pt::mm(20.0, 15.0),
    };
    let round = pad(PadShape::Round, Pt::mm(1.0, 1.0));
    assert_eq!(open(round.clone(), Pt::mm(12.5, 12.5), arc.clone()), 1);
    assert_eq!(open(round, Pt::mm(11.5, 11.5), arc), 0);
}
#[test]
fn an_unplated_pad_needs_no_connection() {
    let mut b = samples::divider().board.unwrap();
    let (k, mut f) = b.footprints.pop_first().unwrap();
    let net = NetName("x".into());
    (f.at, f.nets) = (Pt::default(), [("1".into(), net.clone())].into());
    let pad = |x: f64, plated| Pad {
        number: "1".into(),
        at: Pt::mm(x, 0.0),
        size: Pt::mm(3.0, 3.0),
        shape: PadShape::Round,
        drill: Some(Drill {
            size: Pt::mm(1.0, 1.0),
            plated,
        }),
        layers: vec![F_CU, B_CU],
        ..f.footprint.pads[0].clone()
    };
    let mut open = |plated| {
        let mut f = f.clone();
        f.footprint.pads = vec![pad(0.0, true), pad(10.0, plated)];
        b.footprints = [(k, f)].into();
        (b.tracks, b.vias, b.zones) = Default::default();
        ratsnest(&b).len()
    };
    assert_eq!((open(true), open(false)), (1, 0));
}

/// Root: a box "CH" of `n` channels with IN on a bus and VCC in common; inside, IN - part - VCC and a label MID.
fn channels(n: u16) -> Project {
    let mut p = Project {
        root: SheetId(1),
        ..Project::default()
    };
    let bus = format!("IN[1..{n}]");
    let main = vec![
        label(&[(0, 0), (0, 50)], &bus),
        label(&[(0, 90), (20, 90)], "IN2"),
        label(&[(200, 0), (200, 50)], "RAIL"),
    ];
    add_sheet(&mut p, 1, "Main", main);
    let inside = vec![
        label(&[(0, 0), (1, 0)], "IN"),
        label(&[(0, 5), (1, 5)], "VCC"),
        label(&[(0, 9), (1, 9)], "MID"),
    ];
    add_sheet(&mut p, 2, "CH", inside);
    child(&mut p, 1, 2, &[("Repeat(IN)", (0, 50)), ("VCC", (200, 50))]);
    p.sheets.get_mut(&SheetId(1)).unwrap().children[0].repeat = n;
    p
}
#[test]
fn a_repeated_port_is_a_bus_and_any_other_joins_the_channels() {
    let p = channels(4);
    assert!(p.check_channels().is_ok());
    let (nets, findings) = extract(&p);
    assert!(findings.is_empty(), "{findings:?}");
    let wires = |n: &str| nets.iter().find(|x| x.name.0 == n).unwrap().wires.len();
    assert_eq!(wires("RAIL"), 5, "the wire outside and one in each channel");
    assert_eq!((wires("IN1"), wires("IN2"), wires("IN4")), (1, 2, 1));
    for n in 1..=4 {
        assert_eq!(wires(&format!("CH{n}/MID")), 1);
    }
    // The first channel keeps the ids of the drawing, the others have their own, for ever.
    let uses = p.uses();
    assert_eq!(uses[1].id, SheetId(2));
    let ids: std::collections::BTreeSet<_> = uses.iter().map(|u| u.symbol(SymbolId(7))).collect();
    assert_eq!(ids.len(), 4);
    assert_eq!(
        uses[2].symbol(SymbolId(7)).0,
        40_662_907_112_777_106_397_111_560_077_567_314_224,
        "written into boards, so it must not change"
    );
}
#[test]
fn a_fault_in_every_channel_is_said_once_and_about_the_drawing() {
    let mut p = channels(4);
    p.sheets
        .get_mut(&SheetId(2))
        .unwrap()
        .wires
        .retain(|_, w| w.net_name.as_deref() != Some("IN"));
    let findings = extract(&p).1;
    let [f] = &findings[..] else {
        panic!("{findings:?}")
    };
    assert_eq!(f.code, "port-without-label");
    assert!(
        f.message.ends_with("(and in 3 more channels)"),
        "{}",
        f.message
    );
    assert_eq!(f.subjects, [Item::Sheet(SheetId(1), SheetId(2))]);
}
#[test]
fn channels_without_an_end_are_refused() {
    let mut p = channels(4);
    let again = Sheet {
        name: "Again".into(),
        same_as: Some(SheetId(2)),
        ..Default::default()
    };
    p.sheets.insert(SheetId(3), again.clone());
    child(&mut p, 1, 3, &[]);
    assert!(p.check_channels().is_ok());
    assert_eq!(p.uses().len(), 6);
    let names: Vec<_> = p.uses().into_iter().map(|u| u.suffix).collect();
    assert_eq!(names, ["", "_CH1", "_CH2", "_CH3", "_CH4", "_Again"]);
    // Two names that would read alike stay apart.
    let mut alike = p.clone();
    alike.sheets.get_mut(&SheetId(3)).unwrap().name = "CH 2".into();
    let last = alike.uses().pop().unwrap();
    assert_eq!(
        (last.name.as_str(), last.suffix.as_str()),
        ("CH 2_2", "_CH2_2")
    );
    let mut inside = p.clone();
    let c = inside.sheets.get_mut(&SheetId(1)).unwrap().children.pop();
    inside
        .sheets
        .get_mut(&SheetId(2))
        .unwrap()
        .children
        .extend(c);
    assert!(inside.check_channels().is_err());
    let mut lost = p.clone();
    lost.sheets.get_mut(&SheetId(3)).unwrap().same_as = Some(SheetId(9));
    assert!(lost.check_channels().is_err());
    let mut drawn = p;
    drawn.sheets.get_mut(&SheetId(3)).unwrap().paper = "A4".into();
    assert!(drawn.check_channels().is_err());
}
#[test]
fn different_faults_of_one_symbol_are_all_said() {
    let mut p = channels(2);
    let amp = PartUnit::default();
    let part = Part {
        name: "DUAL".into(),
        units: vec![amp.clone(), amp.clone(), amp],
        ..samples::divider().parts.into_values().next().unwrap()
    };
    p.parts.insert(PartId(9), part);
    let y = Symbol {
        part: PartId(9),
        designator: "U1".into(),
        unit: 1,
        ..samples::divider().symbols().next().unwrap().1.clone()
    };
    let ch = p.sheets.get_mut(&SheetId(2)).unwrap();
    ch.symbols.insert(SymbolId(7), y);
    let all = erc(&p).into_iter().filter(|f| f.code == "unit-missing");
    let all: Vec<String> = all.map(|f| f.message).collect();
    let want =
        ["B", "C"].map(|u| format!("U1_CH1 unit {u} is not placed (and in 1 more channels)"));
    assert_eq!(all, want);
}
#[test]
fn a_design_that_would_not_end_or_fit_is_refused_at_once() {
    // CH shows itself again, 64 times, under a long name.
    let mut p = channels(64);
    let again = Sheet {
        name: "x".repeat(200),
        same_as: Some(SheetId(2)),
        ..Default::default()
    };
    p.sheets.insert(SheetId(3), again);
    let mut inside = p.clone();
    child(&mut inside, 2, 3, &[]);
    assert_eq!(
        inside.check_channels(),
        Err("a sheet contains itself".into())
    );
    p.sheets.get_mut(&SheetId(3)).unwrap().name = "x".repeat(300);
    assert!(p.check_channels().unwrap_err().contains("longer than"));

    type Edit = fn(&mut Sheet);
    let edits: [Edit; 5] = [
        |s| s.junctions = vec![Pt::default(); 10_000],
        |s| s.no_connects = vec![Pt::default(); 10_000],
        |s| s.wires.values_mut().next().unwrap().path = vec![Pt::default(); 10_000],
        |s| s.wires.values_mut().next().unwrap().net_name = Some("x".repeat(2_000_000)),
        |s| {
            let port = |n: usize| (format!("P{n}"), Pt::default());
            s.children.push(SheetRef {
                sheet: SheetId(4),
                at: Pt::default(),
                size: Pt::new(1, 1),
                ports: (0..10_000).map(port).collect(),
                repeat: 0,
                channel: None,
            });
        },
    ];
    for (i, edit) in edits.into_iter().enumerate() {
        let mut p = channels(64);
        add_sheet(&mut p, 4, "Sub", vec![]);
        edit(p.sheets.get_mut(&SheetId(2)).unwrap());
        let e = p.check_channels().expect_err(&i.to_string());
        assert!(e.contains("the channels hold more than"), "{i}: {e}");
    }
}

/// A pin of its own on a short wire with this label.
fn pin_on(p: &mut Project, sheet: u128, n: &mut i64, name: &str) {
    *n += 1;
    let id = 10_000 + *n as u128;
    let s = p.sheets.get_mut(&SheetId(sheet)).unwrap();
    let y = 1000 + *n * 10;
    s.wires.insert(WireId(id), label(&[(0, y), (50, y)], name));
    let symbol = Symbol {
        unit: 0,
        part: PartId(1),
        designator: format!("T{n}"),
        at: Pt::new(0, y),
        rot: Angle(0),
        mirror: false,
        fields: BTreeMap::new(),
        spice_override: None,
    };
    s.symbols.insert(SymbolId(id), symbol);
}
type Ports = Vec<(String, (i64, i64))>;
/// Random hierarchies with harnesses, and the same ones with every member drawn as a wire and a port of its own.
#[test]
fn a_harness_is_its_members_drawn_one_by_one() {
    let mut seed = 7;
    let mut joined = 0;
    for round in 0..400 {
        // Each harness with its members, written out by hand here.
        let count = 1 + random(&mut seed, 3);
        let mut a: Vec<String> = ["SCK", "MOSI", "CS"][..count as usize]
            .iter()
            .map(|x| x.to_string())
            .collect();
        let mut text = a.join(" ");
        if random(&mut seed, 2) == 0 {
            text += " D[2..0]";
            a.extend(["D2", "D1", "D0"].map(String::from));
        }
        let mut b = vec!["IRQ".to_string()];
        b.extend(a.iter().map(|m| format!("X.{m}")));
        b.push("CS".into());
        let kinds = [("SPI", a), ("CARD", b)];
        let part = Part {
            name: "T".into(),
            prefix: "T".into(),
            pins: vec![Pin {
                unit: 0,
                hidden: false,
                number: "1".into(),
                name: "1".into(),
                at: Pt::default(),
                dir: Angle(0),
                kind: PinKind::Passive,
            }],
            ..Part::default()
        };
        let mut p = sheet(vec![], vec![]);
        p.parts.insert(PartId(1), part);
        p.harnesses.insert("SPI".into(), text);
        p.harnesses.insert("CARD".into(), "IRQ X{SPI} CS".into());
        let sheets = 2 + random(&mut seed, 3) as u128;
        for id in 2..=sheets {
            add_sheet(&mut p, id, &format!("S{id}"), vec![]);
        }
        let mut q = p.clone();
        q.harnesses.clear();
        let name = |prefix: &str, m: &str| {
            if prefix.is_empty() {
                m.to_string()
            } else {
                format!("{prefix}.{m}")
            }
        };
        for id in 2..=sheets {
            let up = 1 + random(&mut seed, id as u64 - 1) as u128;
            let (mut harness, mut single): (Ports, Ports) = Default::default();
            for k in 0..=random(&mut seed, 2) {
                let (kind, members) = &kinds[random(&mut seed, 2) as usize];
                let inside = ["", "P", "Q"][random(&mut seed, 3) as usize];
                let outside = ["", "P", "M"][random(&mut seed, 3) as usize];
                let y = id as i64 * 10_000 + k * 1000;
                harness.push((format!("{inside}{{{kind}}}"), (0, y)));
                let w = label(&[(-500, y), (0, y)], &format!("{outside}{{{kind}}}"));
                let key = WireId(id * 1000 + k as u128 * 100);
                let s = p.sheets.get_mut(&SheetId(up)).unwrap();
                s.wires.insert(key, w);
                for (i, m) in members.iter().enumerate() {
                    let y = y + i as i64 * 10;
                    single.push((name(inside, m), (0, y)));
                    let w = label(&[(-500, y), (0, y)], &name(outside, m));
                    let s = q.sheets.get_mut(&SheetId(up)).unwrap();
                    s.wires.insert(WireId(key.0 + i as u128), w);
                }
            }
            for (p, ports) in [(&mut p, &harness), (&mut q, &single)] {
                let ports: Vec<_> = ports.iter().map(|x| (x.0.as_str(), x.1)).collect();
                child(p, up, id, &ports);
                let c = p.sheets.get_mut(&SheetId(up)).unwrap();
                c.children.last_mut().unwrap().repeat = if id % 3 == 0 { 2 } else { 0 };
            }
        }
        let (mut n, mut m) = (0, 0);
        for _ in 0..25 {
            let on = 1 + random(&mut seed, sheets as u64) as u128;
            let (_, members) = &kinds[random(&mut seed, 2) as usize];
            let member = &members[random(&mut seed, members.len() as u64) as usize];
            let prefix = ["", "P", "Q", "M"][random(&mut seed, 4) as usize];
            pin_on(&mut p, on, &mut n, &name(prefix, member));
            pin_on(&mut q, on, &mut m, &name(prefix, member));
        }
        let pins = |p: &Project| -> BTreeSet<Vec<PinRef>> {
            let nets = extract(p).0.into_iter();
            nets.map(|n| {
                let mut all: Vec<_> = n.pins.into_iter().map(|x| x.1).collect();
                all.sort();
                all
            })
            .filter(|n| !n.is_empty())
            .collect()
        };
        let (p, q) = (pins(&p), pins(&q));
        joined += q.iter().filter(|n| n.len() > 1).count();
        assert_eq!(p, q, "round {round}");
    }
    assert!(joined > 1000, "{joined}");
}
#[test]
fn what_is_wrong_with_a_harness_is_said() {
    let mut p = sheet(
        vec![
            label(&[(0, 0), (100, 0)], "A{SPI}"),
            label(&[(50, 0), (50, 50)], "CS"),
            label(&[(0, 100), (100, 100)], "A.SKC"),
            label(&[(0, 200), (100, 200)], "B{I2S}"),
            label(&[(0, 300), (100, 300)], "~{CS}"),
        ],
        vec![],
    );
    p.harnesses.insert("SPI".into(), "SCK CS".into());
    let said = extract(&p).1;
    let has = |code: &str, text: &str| {
        let found = said
            .iter()
            .any(|f| f.code == code && f.message.contains(text));
        assert!(found, "{code} {text}: {said:?}");
    };
    has("bus-member-missing", "call it A.CS");
    has("harness-member-unknown", "A.SKC");
    has("harness-member-missing", "SCK, CS of A{SPI}");
    has("bus-name", "B{I2S}");
    assert_eq!(said.iter().filter(|f| f.code == "bus-name").count(), 1);
    // Signals are joined by what they are, never by their place.
    let mut p = sheet(vec![label(&[(0, 0), (100, 0)], "{SCK DATA}")], vec![]);
    p.harnesses.insert("SPI".into(), "SCK CS".into());
    let inside = vec![label(&[(0, 0), (9, 0)], "A{SPI}")];
    add_sheet(&mut p, 2, "S", inside);
    child(&mut p, 1, 2, &[("A{SPI}", (100, 0))]);
    let said = extract(&p).1;
    let lost = said.iter().find(|f| f.severity == Severity::Error).unwrap();
    assert!(lost.message.contains("no member DATA"), "{said:?}");
}

#[test]
fn signals_of_a_harness_never_join_by_their_place() {
    // The port inside, the wire outside, and the pairs that may be together.
    for (port, outside, pairs) in [
        ("{SPI}", "{UART}", 0),
        ("{SPI}", "D[0..3]", 0),
        ("{SPI}", "{CS MISO MOSI CLK}", 0),
        ("{SPI}", "{CS MISO MOSI SCK}", 4),
        ("{SPI}", "X{SPI}", 4),
        ("{UART SCK}", "D[0..4]", 0),
        ("{A B}", "D[0..1]", 2),
    ] {
        let mut p = sheet(vec![], vec![]);
        p.harnesses.insert("SPI".into(), "SCK MOSI MISO CS".into());
        p.harnesses.insert("UART".into(), "TX RX RTS CTS".into());
        p.parts.insert(
            PartId(1),
            Part {
                name: "T".into(),
                prefix: "T".into(),
                pins: vec![Pin {
                    unit: 0,
                    hidden: false,
                    number: "1".into(),
                    name: "1".into(),
                    at: Pt::default(),
                    dir: Angle(0),
                    kind: PinKind::Passive,
                }],
                ..Part::default()
            },
        );
        add_sheet(&mut p, 2, "S", vec![]);
        child(&mut p, 1, 2, &[(port, (0, 0))]);
        let s = p.sheets.get_mut(&SheetId(1)).unwrap();
        s.wires
            .insert(WireId(1), label(&[(0, 0), (500, 0)], outside));
        let mut n = 0;
        for (sheet, name) in [(2, port), (1, outside)] {
            for m in bus_members(&p.harnesses.clone(), name).unwrap() {
                pin_on(&mut p, sheet, &mut n, &m);
            }
        }
        let (nets, said) = extract(&p);
        let joined = nets.iter().filter(|n| n.pins.len() > 1).count();
        assert_eq!(joined, pairs, "{port} {outside}");
        let told = said
            .iter()
            .any(|f| f.severity == Severity::Error && f.code.contains("harness"));
        assert_eq!(told, pairs == 0, "{port} {outside}: {said:?}");
    }
}
#[test]
fn hostile_harnesses_end_at_once() {
    let mut all = Harnesses::new();
    let many = |n: &str| vec![format!("X{{{n}}}"); 2000].join(" ");
    all.insert("E".into(), String::new());
    for (k, inner) in [
        ("A", "E"),
        ("B", "A"),
        ("C", "B"),
        ("D", "C"),
        ("LOOP", "LOOP"),
    ] {
        all.insert(k.into(), many(inner));
    }
    let start = std::time::Instant::now();
    for k in ["A", "B", "C", "D", "LOOP"] {
        assert!(bus_members(&all, &format!("Y{{{k}}}")).is_none());
        assert!(bus_members(&all, &format!("{{{k} {k}}}")).is_none());
    }
    assert!(start.elapsed().as_millis() < 500);
}
