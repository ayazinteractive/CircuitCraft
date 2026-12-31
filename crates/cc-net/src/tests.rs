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
        number: n.into(),
        name: n.into(),
        at: Pt::new(x, 0),
        dir: Angle(0),
        kind: PinKind::Passive,
    };
    let pad = |n: &str, x| Pad {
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
            name: "x".into(),
            nets: vec![name("in")],
            limits: Limits::default(),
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
