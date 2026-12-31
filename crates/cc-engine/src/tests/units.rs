//! Parts placed unit by unit.
use super::*;

const G: i64 = 1_270_000;
const CARD: &str = ".subckt AMP 1 2 3 4 5 6 7 8\nE1 1 0 3 2 1k\nE2 7 0 5 6 1k\nR1 8 4 10k\n.ends";
/// Two amplifiers and a supply unit on SO-8, with the numbers of an LM358.
fn dual() -> Part {
    let pin = |unit, n: &str, name: &str, x: i64, y: i64, kind| Pin {
        unit,
        hidden: false,
        number: n.into(),
        name: name.into(),
        at: Pt::new(x * G, y * G),
        dir: Angle(if x < 0 { 180_000 } else { 0 }),
        kind,
    };
    let amp = |u, out: &str, neg: &str, pos: &str| {
        [
            pin(u, out, "~", 6, 0, PinKind::Output),
            pin(u, neg, "-", -6, 2, PinKind::Input),
            pin(u, pos, "+", -6, -2, PinKind::Input),
        ]
    };
    let body = |r: i64| Drawing {
        layer: LayerId(0),
        width: Nm(150_000),
        kind: DrawingKind::Circle {
            c: Pt::default(),
            r: Nm(r * G),
        },
    };
    let unit = |r| PartUnit {
        drawings: vec![body(r)],
        ..Default::default()
    };
    let soic = samples::parts();
    let pads = soic.iter().filter_map(|x| x.footprint.as_ref());
    let pad = pads.flat_map(|f| &f.pads).next().unwrap().clone();
    let pads = (1..=8).map(|n: i64| Pad {
        number: n.to_string(),
        at: Pt::new(n * 2_000_000, 0),
        ..pad.clone()
    });
    let mut pins = [amp(1, "1", "2", "3"), amp(2, "7", "6", "5")].concat();
    pins.push(pin(3, "4", "V-", 0, 6, PinKind::PowerIn));
    pins.push(pin(3, "8", "V+", 0, -6, PinKind::PowerIn));
    let mut part = Part {
        name: "DUAL".into(),
        prefix: "U".into(),
        pins,
        footprint: Some(Footprint {
            name: "SO-8".into(),
            pads: pads.collect(),
            ..Default::default()
        }),
        spice: Some(SpiceModel {
            element: 'X',
            nodes: (1..=8).map(|n| n.to_string()).collect(),
            card: Some(CARD.into()),
        }),
        units: vec![unit(4), unit(4), unit(2)],
        ..Default::default()
    };
    part.arrange_units();
    part
}
fn ok(s: &mut Session, id: &str, v: Value) -> Value {
    s.execute(id, &v)
        .unwrap_or_else(|e| panic!("{id} {v}: {e:?}"))
}
fn no(s: &mut Session, id: &str, v: Value) -> String {
    let before = s.project().clone();
    let e = s.execute(id, &v).unwrap_err();
    assert_eq!(before, *s.project());
    e.message
}
fn start(part: Part) -> (Session, String) {
    let mut s = Session::new(Project::default());
    ok(&mut s, "project.new", json!({}));
    let v = ok(&mut s, "library.part_save", json!({"part": part}));
    let id = v["id"].as_str().unwrap().to_string();
    (s, id)
}
fn put(s: &mut Session, part: &str, unit: u8, name: Option<&str>, at: Pt) -> String {
    let mut v = json!({"part": part, "unit": unit, "at": at});
    if let Some(n) = name {
        v["designator"] = n.into();
    }
    let v = ok(s, "schematic.place", v);
    v["id"].as_str().unwrap().into()
}
fn codes(s: &mut Session) -> Vec<String> {
    let v = ok(s, "erc.run", json!({}));
    let all = v["findings"].as_array().unwrap().iter();
    all.map(|f| {
        format!(
            "{}: {}",
            f["code"].as_str().unwrap(),
            f["message"].as_str().unwrap()
        )
    })
    .collect()
}
fn labels(s: &Session) -> Vec<String> {
    let mut v: Vec<_> = s.project().symbols().map(|x| x.1.label()).collect();
    v.sort();
    v
}
/// A buffer, an amplifier and their supply; `split` draws the three units on their own, in the same places.
fn circuit(part: &Part, split: bool) -> Session {
    let (mut s, id) = start(part.clone());
    let home = Pt::new(100 * G, 100 * G);
    if split {
        for u in 1..=3 {
            let name = (u > 1).then_some("U1");
            let at = home + part.units[usize::from(u) - 1].at;
            put(&mut s, &id, u, name, at);
        }
    } else {
        put(&mut s, &id, 0, None, home);
    }
    for (n, (name, value, x, y)) in [
        ("R", "1k", 20, 20),
        ("R", "10k", 20, 50),
        ("R", "2k", 20, 80),
        ("V", "5", 20, 110),
    ]
    .into_iter()
    .enumerate()
    {
        let n = if name == "V" { 1 } else { n + 1 };
        let v = json!({"part": name, "designator": format!("{name}{n}"), "value": value, "at": Pt::new(x * G, y * G)});
        ok(&mut s, "schematic.place", v);
    }
    ok(
        &mut s,
        "schematic.place",
        json!({"part": "GND", "at": Pt::new(20 * G, 140 * G)}),
    );
    let gnd = s
        .project()
        .symbols()
        .find(|x| x.1.designator.starts_with('#') || x.1.designator.starts_with("GND"));
    let gnd = gnd.map(|x| x.1.designator.clone()).unwrap();
    // The names say what is meant whatever way the wires run.
    for (net, pins) in [
        ("IN", &["R1.1", "U1.3", "V1.1"][..]),
        ("BUF", &["U1.1", "U1.2", "R1.2", "R2.1", "U1.5"]),
        ("OUT", &["U1.7", "R2.2", "R3.1"]),
        ("FB", &["U1.6", "R3.2"]),
        ("VP", &["U1.8"]),
        ("0", &["U1.4", "V1.2"]),
    ] {
        for pin in pins {
            let (sheet, at) = spot(&s, pin);
            let to = at + Pt::new(G / 2, G / 2);
            let v = json!({"sheet": sheet, "path": [at, to], "net_name": net});
            ok(&mut s, "schematic.wire", v);
        }
    }
    let _ = gnd;
    s
}
fn spot(s: &Session, name: &str) -> (SheetId, Pt) {
    let (d, pin) = name.split_once('.').unwrap();
    let p = s.project();
    for (k, sheet) in &p.sheets {
        for y in sheet.symbols.values().filter(|y| y.designator == d) {
            if let Some(n) = p
                .shown_part(y)
                .unwrap()
                .pins
                .iter()
                .find(|n| n.number == pin)
            {
                return (*k, cc_geom::place(n.at, y.at, y.rot, y.mirror));
            }
        }
    }
    panic!("no pin {name}")
}
/// What leaves the schematic: nets, simulation deck, BOM and board.
fn netlists(s: &mut Session) -> Vec<String> {
    let nets = ok(s, "net.list", json!({}));
    let nets = nets["nets"].as_array().unwrap().iter();
    let mut out: Vec<String> = nets
        .map(|n| {
            let mut pins: Vec<_> = n["pins"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p.to_string())
                .collect();
            pins.sort();
            format!("{} {pins:?}", n["name"])
        })
        .collect();
    if s.project().parts.values().any(|p| p.name == "DUAL") {
        out.push(
            ok(s, "sim.deck", json!({}))["deck"]
                .as_str()
                .unwrap()
                .into(),
        );
    }
    out.push(cc_fab::bom_csv(s.project()));
    ok(s, "board.update_from_schematic", json!({}));
    let b = s.project().board.as_ref().unwrap();
    let mut placed: Vec<_> = b
        .footprints
        .values()
        .map(|f| format!("{} {:?} {:?}", f.designator, f.at, f.nets))
        .collect();
    placed.sort();
    out.extend(placed);
    out
}
#[test]
fn units_and_the_whole_part_give_the_same_netlists() {
    let mut parts = vec![dual()];
    let lm358 = cc_library::open_default(&Cancel::default()).ok();
    match lm358.and_then(|i| {
        i.part(
            "Amplifier_Operational:LM358",
            Some("Package_SO:SOIC-8_3.9x4.9mm_P1.27mm"),
        )
        .ok()
    }) {
        Some(p) => parts.push(p),
        None => eprintln!("skipped: no LM358 installed"),
    }
    for part in parts {
        let (mut a, mut b) = (circuit(&part, true), circuit(&part, false));
        let (a, b) = (netlists(&mut a), netlists(&mut b));
        assert_eq!(a, b, "{}", part.name);
        assert!(
            a.iter()
                .any(|l| l.contains("BUF") && l.contains("U1.5") && l.contains("U1.1")),
            "{a:?}"
        );
        assert_eq!(
            a.iter().filter(|l| l.starts_with("U1 ")).count(),
            1,
            "one footprint"
        );
    }
}
#[test]
fn a_component_is_edited_as_one() {
    let (mut s, part) = start(dual());
    let at = |x: i64| Pt::new(x * 20 * G, 0);
    let a = put(&mut s, &part, 1, None, at(1));
    ok(
        &mut s,
        "schematic.set_field",
        json!({"id": a, "key": "value", "value": "LM358"}),
    );
    let b = put(&mut s, &part, 2, Some("U1"), at(2));
    let id = |x: &str| SymbolId::try_from(x.to_string()).unwrap();
    let field = |s: &Session, x: &str, k: &str| {
        s.project()
            .symbols()
            .find(|y| y.0 == id(x))
            .unwrap()
            .1
            .fields
            .get(k)
            .cloned()
    };
    assert_eq!(
        field(&s, &b, "value").as_deref(),
        Some("LM358"),
        "a new unit has the fields"
    );
    assert_eq!(labels(&s), ["U1A", "U1B"]);
    let erc = codes(&mut s);
    assert!(
        erc.contains(&"unit-missing: U1 unit C (power) is not placed".into()),
        "{erc:?}"
    );
    assert!(
        !erc.iter()
            .any(|e| e.contains("duplicate") || e.contains("mismatch")),
        "{erc:?}"
    );
    // Taken, unknown, and a pin on a unit that is not there.
    assert!(
        no(
            &mut s,
            "schematic.place",
            json!({"part": part, "unit": 2, "at": at(3), "designator": "U1"})
        )
        .contains("already")
    );
    assert!(
        no(
            &mut s,
            "schematic.place",
            json!({"part": part, "unit": 4, "at": at(3)})
        )
        .contains("3 units")
    );
    assert!(
        no(
            &mut s,
            "schematic.connect",
            json!({"from": "U1.8", "to": "U1.1"})
        )
        .contains("unit C")
    );
    let deck = no(&mut s, "sim.deck", json!({}));
    assert!(
        deck.contains("pin 8 is open, because unit C (power) is not placed"),
        "{deck}"
    );
    // One change reaches both.
    ok(
        &mut s,
        "schematic.set_fields",
        json!({"ids": [b], "fields": {"dnp": "yes", "designator": "U5"}}),
    );
    assert_eq!(
        (labels(&s), field(&s, &a, "dnp").as_deref()),
        (vec!["U5A".into(), "U5B".to_string()], Some("yes"))
    );
    let v = ok(
        &mut s,
        "schematic.replace",
        json!({"find": "LM", "with": "TL"}),
    );
    assert_eq!(
        (v["count"].as_u64(), field(&s, &b, "value").as_deref()),
        (Some(1), Some("TL358"))
    );
    let v = ok(&mut s, "variant.set", json!({"name": "lite"}));
    ok(
        &mut s,
        "variant.assign",
        json!({"id": v["id"], "symbols": [a], "fitted": false}),
    );
    assert_eq!(
        s.project()
            .variants
            .values()
            .next()
            .unwrap()
            .not_fitted
            .len(),
        2
    );
    let rows = ok(&mut s, "schematic.parts", json!({}));
    assert_eq!(rows["rows"].as_array().unwrap().len(), 1, "{rows}");
    assert_eq!(rows["rows"][0]["symbols"].as_array().unwrap().len(), 2);
    // Units move on their own; the board keeps its footprint when the first one goes.
    ok(&mut s, "schematic.move", json!({"id": b, "to": at(4)}));
    ok(&mut s, "board.update_from_schematic", json!({}));
    let board = |s: &Session| {
        let b = s.project().board.as_ref().unwrap();
        b.footprints
            .iter()
            .map(|(k, f)| (*k, f.nets.len()))
            .collect::<Vec<_>>()
    };
    let before = board(&s);
    assert_eq!(
        (before.len(), before[0].1),
        (1, 6),
        "pads of both units have nets, those of C do not"
    );
    let sheet = s.project().root;
    ok(
        &mut s,
        "edit.delete",
        json!({"items": [Item::Symbol(sheet, id(&a))]}),
    );
    ok(&mut s, "board.update_from_schematic", json!({}));
    let after = board(&s);
    assert_eq!((after[0].0, after[0].1), (before[0].0, 3));
    // Another unit in the same place, but not one that is taken.
    put(&mut s, &part, 1, Some("U5"), at(6));
    assert!(no(&mut s, "schematic.set_unit", json!({"id": b, "unit": 1})).contains("already"));
    assert!(no(&mut s, "schematic.set_unit", json!({"id": b, "unit": 0})).contains("Delete"));
    ok(&mut s, "schematic.set_unit", json!({"id": b, "unit": 3}));
    assert_eq!(labels(&s), ["U5A", "U5C"]);
}
#[test]
fn copies_and_numbers_keep_units_together() {
    let (mut s, part) = start(dual());
    let at = |x: i64, y: i64| Pt::new(x * 20 * G, y * 20 * G);
    let a = put(&mut s, &part, 1, None, at(1, 0));
    let b = put(&mut s, &part, 2, Some("U1"), at(2, 0));
    let sheet = s.project().root;
    let item = |x: &str| Item::Symbol(sheet, SymbolId::try_from(x.to_string()).unwrap());
    ok(
        &mut s,
        "edit.duplicate",
        json!({"items": [item(&a)], "by": at(0, 1)}),
    );
    assert_eq!(
        labels(&s),
        ["U1A", "U1B", "U2A"],
        "alone it is a new component"
    );
    ok(
        &mut s,
        "edit.duplicate",
        json!({"items": [item(&a), item(&b)], "by": at(0, 2)}),
    );
    assert_eq!(
        labels(&s),
        ["U1A", "U1B", "U2A", "U3A", "U3B"],
        "together they stay together"
    );
    // Units without a number go where there is room, in the order of the sheet.
    let mut loose = Vec::new();
    for (unit, y) in [(2, 0), (2, 1), (1, 2), (3, 3)] {
        loose.push(put(&mut s, &part, unit, None, at(5, y)));
    }
    // As a file from elsewhere may have them.
    let mut p = (**s.project()).clone();
    let all = p.sheets.values_mut().flat_map(|s| &mut s.symbols);
    all.filter(|x| loose.contains(&String::from(*x.0)))
        .for_each(|x| x.1.designator = "U?".into());
    let mut s = Session::new(p);
    ok(&mut s, "schematic.annotate", json!({"scope": "missing"}));
    assert_eq!(
        labels(&s),
        [
            "U1A", "U1B", "U1C", "U2A", "U2B", "U3A", "U3B", "U4A", "U4B"
        ]
    );
    let sizes = |s: &Session| {
        let p = s.project();
        let mut v: Vec<_> = p.symbols().map(|x| p.component(x.0)).collect();
        v.sort();
        v.dedup();
        v
    };
    let before = sizes(&s);
    ok(
        &mut s,
        "schematic.annotate",
        json!({"scope": "all", "order": "across"}),
    );
    assert_eq!(sizes(&s), before, "renumbering splits and joins nothing");
    // The same unit twice, as a file from elsewhere may have it.
    let mut p = (**s.project()).clone();
    let y = p.sheets.values_mut().flat_map(|s| s.symbols.values_mut());
    y.filter(|y| y.unit == 1)
        .for_each(|y| y.designator = "U1".into());
    let mut s = Session::new(p);
    assert!(
        codes(&mut s)
            .iter()
            .any(|e| e == "unit-duplicate: U1A is placed 4 times")
    );
    ok(&mut s, "schematic.annotate", json!({"scope": "missing"}));
    assert!(
        !codes(&mut s).iter().any(|e| e.contains("duplicate")),
        "{:?}",
        labels(&s)
    );
}
#[test]
fn hidden_supply_pins_join_the_net_of_their_name() {
    let mut part = dual();
    for (n, name) in [("4", "GND"), ("8", "VCC")] {
        let pin = part.pins.iter_mut().find(|p| p.number == n).unwrap();
        (pin.hidden, pin.unit) = (true, 0);
        pin.name = name.into();
    }
    part.units.pop();
    let (mut s, id) = start(part);
    let at = |x: i64| Pt::new(x * 20 * G, 0);
    put(&mut s, &id, 1, None, at(1));
    put(&mut s, &id, 2, Some("U1"), at(2));
    ok(
        &mut s,
        "schematic.place",
        json!({"part": "VCC", "at": at(4)}),
    );
    ok(
        &mut s,
        "schematic.place",
        json!({"part": "GND", "at": at(5)}),
    );
    let nets = ok(&mut s, "net.list", json!({}));
    let of = |n: &str| {
        let all = nets["nets"].as_array().unwrap();
        let net = all.iter().find(|x| x["name"] == n).unwrap();
        net["pins"].to_string()
    };
    assert_eq!(of("0").matches("U1.4").count(), 1, "one pin on two units");
    assert!(of("VCC").contains("U1.8"), "{}", of("VCC"));
    let erc = codes(&mut s);
    let told = erc.iter().filter(|e| e.starts_with("hidden-power"));
    assert_eq!(
        told.collect::<Vec<_>>(),
        ["hidden-power: U1: hidden supply pins are on the nets of their names: 4 (GND), 8 (VCC)"]
    );
}
#[test]
fn a_unit_joins_a_component_with_its_own_footprint() {
    let (s, _) = start(dual());
    let mut p = (**s.project()).clone();
    let (mut s, a) = {
        let mut s = Session::new(p.clone());
        let a = put(&mut s, "DUAL", 1, None, Pt::default());
        p = (**s.project()).clone();
        (s, a)
    };
    // As after choosing a footprint: the component has its own copy of the part.
    let (id, old) = p.parts.iter().find(|x| x.1.name == "DUAL").unwrap();
    let (id, mut own) = (PartId(id.0 + 1), old.clone());
    own.footprint.as_mut().unwrap().name = "OTHER".into();
    p.parts.insert(id, own);
    let root = p.root;
    let a = SymbolId(u128::from_str_radix(&a, 16).unwrap());
    p.sheets
        .get_mut(&root)
        .unwrap()
        .symbols
        .get_mut(&a)
        .unwrap()
        .part = id;
    let name = p.sheets[&root].symbols[&a].designator.clone();
    s = Session::new(p);
    put(&mut s, "DUAL", 2, Some(&name), Pt::new(20 * G, 0));
    assert!(
        s.project()
            .symbols()
            .filter(|x| x.1.designator == name)
            .all(|x| x.1.part == id)
    );
}
