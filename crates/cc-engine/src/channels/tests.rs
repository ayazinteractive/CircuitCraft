use crate::Session;
use cc_model::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn ok(s: &mut Session, id: &str, v: Value) -> Value {
    s.execute(id, &v)
        .unwrap_or_else(|e| panic!("{id} {v}: {e:?}"))
}
fn no(s: &mut Session, id: &str, v: Value) -> String {
    let before = s.project().clone();
    let e = s.execute(id, &v).expect_err(&format!("{id} {v}"));
    assert!(std::sync::Arc::ptr_eq(&before, s.project()));
    e.message
}
fn at(x: i64, y: i64) -> Value {
    json!({"x": x * 1_270_000, "y": y * 1_270_000})
}
fn net(s: &mut Session, name: &str, pins: &[String]) {
    ok(s, "schematic.net", json!({"name": name, "pins": pins}));
}
/// An inverting amplifier with a gain of 10. `n` is behind the designators and `own` behind its own nets.
fn amplifier(s: &mut Session, sheet: &Value, n: &str, first: i64, own: &str) {
    let (x, y) = (20 + 60 * first, 60);
    for (part, name, value, dx, dy) in [
        ("OPAMP", "U1", "OPAMP", 20, 0),
        ("R", "R1", "10k", 0, 0),
        ("R", "R2", "100k", 20, -16),
        ("C", "C1", "100p", 32, -16),
    ] {
        let q = json!({"part": part, "designator": format!("{name}{n}"), "value": value,
            "at": at(x + dx, y + dy), "sheet": sheet});
        ok(s, "schematic.place", q);
    }
    let pin = |p: &str| {
        let (a, b) = p.split_once('.').unwrap();
        format!("{a}{n}.{b}")
    };
    let all = |v: &[&str]| v.iter().map(|p| pin(p)).collect::<Vec<_>>();
    net(s, &format!("IN{own}"), &all(&["R1.1"]));
    net(
        s,
        &format!("FB{own}"),
        &all(&["R1.2", "U1.2", "R2.1", "C1.1"]),
    );
    net(s, &format!("OUT{own}"), &all(&["U1.6", "R2.2", "C1.2"]));
    net(s, "GND", &all(&["U1.3"]));
    net(
        s,
        &format!("VP{}", if n.is_empty() { "" } else { "S" }),
        &all(&["U1.7"]),
    );
    net(
        s,
        &format!("VN{}", if n.is_empty() { "" } else { "S" }),
        &all(&["U1.4"]),
    );
}
/// Supplies, one source for each channel and a load at each output.
fn around(s: &mut Session) {
    let root = json!(s.project().root);
    for (i, (name, value, net_name)) in [("V1", "5", "VPS"), ("V2", "-5", "VNS")].iter().enumerate()
    {
        let q = json!({"part": "V", "designator": name, "value": value, "at": at(20 + 20 * i as i64, 200), "sheet": root});
        ok(s, "schematic.place", q);
        net(s, net_name, &[format!("{name}.1")]);
        net(s, "GND", &[format!("{name}.2")]);
    }
    for k in 1..=4i64 {
        let q = json!({"part": "V", "designator": format!("V1{k}"), "value": format!("0.0{k}"), "at": at(100 + 20 * k, 200), "sheet": root});
        ok(s, "schematic.place", q);
        let q = json!({"part": "R", "designator": format!("R1{k}"), "value": "2k", "at": at(200 + 20 * k, 200), "sheet": root});
        ok(s, "schematic.place", q);
        net(s, &format!("IN{k}"), &[format!("V1{k}.1")]);
        net(s, &format!("OUT{k}"), &[format!("R1{k}.1")]);
        net(s, "GND", &[format!("V1{k}.2"), format!("R1{k}.2")]);
    }
}
fn flat() -> Session {
    let mut s = Session::new(Project::default());
    ok(&mut s, "project.new", json!({}));
    let root = json!(s.project().root);
    for k in 1..=4 {
        amplifier(&mut s, &root, &format!("_CH{k}"), k, &k.to_string());
    }
    around(&mut s);
    s
}
fn channels() -> (Session, SheetId) {
    let mut s = Session::new(Project::default());
    ok(&mut s, "project.new", json!({}));
    let q = json!({"name": "CH", "at": at(20, 20), "size": at(20, 20)});
    let sheet = ok(&mut s, "schematic.sheet_add", q)["id"].clone();
    amplifier(&mut s, &sheet, "", 0, "");
    around(&mut s);
    let message = no(
        &mut s,
        "schematic.sheet_port",
        json!({"sheet": sheet, "name": "Repeat(IN)", "at": at(20, 25)}),
    );
    assert!(message.contains("schematic.sheet_set"), "{message}");
    ok(
        &mut s,
        "schematic.sheet_set",
        json!({"sheet": sheet, "channels": 4}),
    );
    for (name, y, wire) in [
        ("Repeat(IN)", 25, "IN[1..4]"),
        ("VP", 30, "VPS"),
        ("VN", 35, "VNS"),
    ] {
        ok(
            &mut s,
            "schematic.sheet_port",
            json!({"sheet": sheet, "name": name, "at": at(20, y)}),
        );
        ok(
            &mut s,
            "schematic.wire",
            json!({"path": [at(20, y), at(10, y)], "net_name": wire}),
        );
    }
    ok(
        &mut s,
        "schematic.sheet_port",
        json!({"sheet": sheet, "name": "Repeat(OUT)", "at": at(40, 25)}),
    );
    ok(
        &mut s,
        "schematic.wire",
        json!({"path": [at(40, 25), at(50, 25)], "net_name": "OUT[1..4]"}),
    );
    (s, serde_json::from_value(sheet).unwrap())
}
/// Pins by net; the nets that only a channel has are named after it, so they are compared by what is on them.
fn netlist(s: &mut Session) -> BTreeSet<Vec<String>> {
    let v = ok(s, "net.list", json!({}));
    let pins = |n: &Value| {
        let mut p: Vec<String> = serde_json::from_value(n["pins"].clone()).unwrap();
        // Power ports are drawn once in each channel or once in all; they are names, not parts.
        p.retain(|x| !x.starts_with('#'));
        p.sort();
        p
    };
    let all = v["nets"].as_array().unwrap().iter().map(pins);
    all.filter(|p| !p.is_empty()).collect()
}
fn figures(s: &mut Session) -> BTreeMap<String, f64> {
    let v = ok(s, "sim.run", json!({"analysis": "Op"}));
    let all = v["vectors"].as_object().unwrap().iter();
    let wanted = all.filter(|(k, _)| k.starts_with("i(") || k.starts_with("v(out"));
    wanted
        .filter(|(k, _)| !k.contains('#'))
        .map(|(k, v)| (k.clone(), v[0].as_f64().unwrap()))
        .collect()
}
#[test]
fn four_channels_are_the_same_circuit_as_four_drawings() {
    let (mut a, (mut b, _)) = (flat(), channels());
    assert_eq!(netlist(&mut a), netlist(&mut b));
    assert_eq!(
        b.project()
            .symbols()
            .filter(|x| x.1.designator.starts_with('U'))
            .count(),
        1
    );
    let csv = |s: &mut Session| ok(s, "export.bom", json!({}))["csv"].clone();
    assert_eq!(csv(&mut a), csv(&mut b));
    assert!(
        csv(&mut b)
            .to_string()
            .contains("U1_CH1,U1_CH2,U1_CH3,U1_CH4")
    );
    let errors = |s: &mut Session| {
        let v = ok(s, "erc.run", json!({}));
        let all = v["findings"].as_array().unwrap().clone();
        all.into_iter()
            .filter(|f| f["severity"] == "Error")
            .collect::<Vec<_>>()
    };
    assert_eq!((errors(&mut a), errors(&mut b)), (vec![], vec![]));
    if cc_spice::version().is_none() {
        return;
    }
    let (a, b) = (figures(&mut a), figures(&mut b));
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    for (k, v) in &a {
        assert!(
            (v - b[k]).abs() <= 1e-6 * v.abs().max(1e-9),
            "{k}: {v} {}",
            b[k]
        );
    }
    for k in 1..=4 {
        let out = b[&format!("v(out{k})")];
        assert!((out + 0.1 * f64::from(k)).abs() < 1e-3, "gain of 10: {out}");
    }
}
fn placed(s: &Session, name: &str) -> (FootprintId, Placed) {
    let b = s.project().board.as_ref().unwrap();
    let f = b.footprints.iter().find(|x| x.1.designator == name);
    let f = f.unwrap_or_else(|| panic!("{name} is not on the board"));
    (*f.0, f.1.clone())
}
#[test]
fn a_footprint_belongs_to_its_channel_whatever_happens_to_the_others() {
    let (mut s, sheet) = channels();
    ok(
        &mut s,
        "schematic.sheet_set",
        json!({"sheet": sheet, "channels": 1}),
    );
    ok(&mut s, "board.update_from_schematic", json!({}));
    let one = placed(&s, "U1");
    ok(
        &mut s,
        "schematic.sheet_set",
        json!({"sheet": sheet, "channels": 4}),
    );
    ok(&mut s, "board.update_from_schematic", json!({}));
    let was: Vec<_> = (1..=4).map(|k| placed(&s, &format!("U1_CH{k}"))).collect();
    assert_eq!(
        (was[0].0, was[0].1.at),
        (one.0, one.1.at),
        "a finished board stays"
    );
    assert_eq!(was[2].1.nets["6"].0, "OUT3");
    assert_eq!(
        ok(&mut s, "board.update_from_schematic", json!({}))["changes"],
        json!([])
    );
    ok(
        &mut s,
        "schematic.sheet_set",
        json!({"sheet": sheet, "channels": 3, "name": "AMP"}),
    );
    ok(&mut s, "board.update_from_schematic", json!({}));
    for (k, f) in was.iter().enumerate().take(3) {
        assert_eq!(placed(&s, &format!("U1_AMP{}", k + 1)).0, f.0);
    }
    let left = s.project().board.as_ref().unwrap().footprints.values();
    assert_eq!(left.filter(|f| f.designator.starts_with("U1")).count(), 3);
    let dir = std::env::temp_dir().join(format!("cc-channels-{}", std::process::id()));
    io::save(s.project(), &dir).unwrap();
    assert_eq!(io::load(&dir).unwrap(), **s.project());
    std::fs::remove_dir_all(&dir).unwrap();
}
#[test]
fn a_sheet_is_used_again_and_its_drawing_is_the_only_one() {
    let (mut s, sheet) = channels();
    let q = json!({"name": "Spare", "at": at(60, 20), "same_as": "CH"});
    let spare = ok(&mut s, "schematic.sheet_add", q)["id"].clone();
    let p = s.project().clone();
    let boxes = &p.sheets[&p.root].children;
    let ports: Vec<_> = boxes[1].ports.iter().map(|x| x.0.as_str()).collect();
    assert_eq!((boxes[1].size, ports), (boxes[0].size, vec!["VP", "VN"]));
    let names = ok(&mut s, "net.list", json!({})).to_string();
    assert!(names.contains("U1_Spare.6") && names.contains("U1_CH4.6"));
    // Nothing is drawn on it, and nothing in a channel is edited there.
    let text = no(
        &mut s,
        "schematic.place",
        json!({"part": "R", "at": at(5, 5), "sheet": spare}),
    );
    assert!(text.contains("another use of the sheet CH"), "{text}");
    for (id, q) in [
        (
            "schematic.set_field",
            json!({"id": "U1_CH2", "key": "value", "value": "X"}),
        ),
        (
            "schematic.connect",
            json!({"from": "U1_CH2.3", "to": "R1.1"}),
        ),
        (
            "schematic.net",
            json!({"name": "A", "pins": ["R2_Spare.1"]}),
        ),
    ] {
        let text = no(&mut s, id, q);
        assert!(text.contains("on sheet CH"), "{text}");
    }
    // An edit reaches every channel in one step.
    ok(
        &mut s,
        "schematic.set_field",
        json!({"id": "R2", "key": "value", "value": "47k"}),
    );
    let csv = ok(&mut s, "export.bom", json!({}))["csv"].to_string();
    assert!(csv.contains("47k") && !csv.contains("100k"), "{csv}");
    ok(&mut s, "edit.undo", json!({}));
    // The drawing stays as long as something shows it.
    let root = s.project().root;
    let (first, again) = (
        json!({"Sheet": [root, sheet]}),
        json!({"Sheet": [root, spare]}),
    );
    let text = no(&mut s, "edit.delete", json!({"items": [first]}));
    assert!(text.contains("Spare"), "{text}");
    // A copy of the second box is a third use, a copy of the first one is a drawing of its own.
    let q = json!({"items": [again], "by": at(30, 0)});
    ok(&mut s, "edit.duplicate", q);
    let of = |s: &Session| {
        s.project()
            .sheets
            .values()
            .filter(|x| x.same_as == Some(sheet))
            .count()
    };
    assert_eq!(of(&s), 2);
    ok(&mut s, "edit.undo", json!({}));
    ok(
        &mut s,
        "edit.duplicate",
        json!({"items": [first], "by": at(60, 0)}),
    );
    assert_eq!(of(&s), 1);
    ok(&mut s, "edit.undo", json!({}));
    ok(&mut s, "edit.delete", json!({"items": [first, again]}));
    assert_eq!(s.project().sheets.len(), 1);
    ok(&mut s, "edit.undo", json!({}));
    let text = no(
        &mut s,
        "schematic.sheet_add",
        json!({"name": "X", "at": at(1, 1), "parent": sheet, "same_as": sheet}),
    );
    assert!(text.contains("contains itself"), "{text}");
}
#[test]
fn a_variant_differs_from_channel_to_channel() {
    let (mut s, _) = channels();
    let id = ok(&mut s, "variant.set", json!({"name": "Two"}))["id"].clone();
    ok(
        &mut s,
        "variant.assign",
        json!({"id": id, "symbols": ["R2_CH3"], "fields": {"value": "22k"}}),
    );
    ok(
        &mut s,
        "variant.assign",
        json!({"id": id, "symbols": ["C1_CH1"], "fitted": false}),
    );
    ok(&mut s, "variant.activate", json!({"id": id}));
    let csv = ok(&mut s, "export.bom", json!({}))["csv"]
        .as_str()
        .unwrap()
        .to_owned();
    let line = |w: &str| {
        csv.lines()
            .find(|l| l.contains(w))
            .unwrap_or_else(|| panic!("{csv}"))
    };
    assert!(
        line("22k").contains("R2_CH3") && !line("22k").contains("R2_CH1"),
        "{csv}"
    );
    assert!(
        line("C1_CH1").ends_with("no") || line("C1_CH1").contains(",no"),
        "{csv}"
    );
    let deck = ok(&mut s, "sim.deck", json!({}))["deck"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !deck.contains("C1_CH1 ") && deck.contains("C1_CH2 "),
        "{deck}"
    );
    let list = ok(&mut s, "variant.list", json!({})).to_string();
    assert!(list.contains("R2_CH3") && list.contains("C1_CH1"));
}
#[test]
fn the_layout_of_one_channel_is_copied_to_the_others() {
    let (mut s, _) = channels();
    ok(&mut s, "board.update_from_schematic", json!({}));
    ok(
        &mut s,
        "board.outline",
        json!({"width": 100_000_000, "height": 80_000_000}),
    );
    let put = |s: &mut Session, name: &str, x: f64, y: f64| {
        ok(s, "board.move", json!({"id": name, "to": Pt::mm(x, y)}));
    };
    for (name, x, y) in [
        ("U1", 15.0, 15.0),
        ("R1", 8.0, 15.0),
        ("R2", 15.0, 9.0),
        ("C1", 15.0, 6.0),
    ] {
        put(&mut s, &format!("{name}_CH1"), x, y);
    }
    let nets: Vec<_> = ["CH1/FB", "OUT1"].to_vec();
    ok(&mut s, "route.auto", json!({"nets": nets}));
    let count = |s: &Session, net: &str| {
        let b = s.project().board.as_ref().unwrap();
        b.tracks
            .values()
            .filter(|t| t.net.as_ref().is_some_and(|n| n.0 == net))
            .count()
    };
    assert!(count(&s, "CH1/FB") > 0);
    let step = json!({"x": 0, "y": 18_000_000});
    let v = ok(
        &mut s,
        "board.copy_layout",
        json!({"from": "CH1", "step": step}),
    );
    assert_eq!(v["copied"].as_array().unwrap().len(), 3, "{v}");
    assert_eq!(
        (&v["left_out"], &v["overlaps"], &v["clashes"]),
        (&json!([]), &json!([]), &json!([])),
        "{v}"
    );
    for k in 2..=4 {
        assert_eq!(count(&s, &format!("CH{k}/FB")), count(&s, "CH1/FB"));
        let y = 15.0 + 18.0 * f64::from(k - 1);
        assert_eq!(placed(&s, &format!("U1_CH{k}")).1.at, Pt::mm(15.0, y));
    }
    let open = |s: &Session| cc_net::ratsnest(s.project().board.as_ref().unwrap());
    assert!(
        !open(&s).iter().any(|x| x.0.0.ends_with("/FB")),
        "every feedback net is connected"
    );
    // Again changes nothing; around a part that was turned the others turn too.
    let before = s.project().clone();
    ok(
        &mut s,
        "board.copy_layout",
        json!({"from": "CH1", "to": ["CH3"], "step": {"x": 0, "y": 36_000_000}}),
    );
    let b = |p: &Project| p.board.as_ref().unwrap().footprints.clone();
    assert_eq!(
        (b(&before), count(&s, "CH3/FB")),
        (b(s.project()), count(&s, "CH1/FB"))
    );
    ok(&mut s, "board.rotate", json!({"id": "U1_CH4"}));
    put(&mut s, "U1_CH4", 60.0, 40.0);
    let v = ok(
        &mut s,
        "board.copy_layout",
        json!({"from": "CH1", "to": ["CH4"]}),
    );
    let (a, z) = (placed(&s, "R1_CH1").1, placed(&s, "R1_CH4").1);
    let d = cc_geom::dist(z.at, Pt::mm(60.0, 40.0));
    assert!((d - 7e6).abs() < 10.0 && z.rot != a.rot, "{v} {z:?}");
    assert!(!open(&s).iter().any(|x| x.0.0 == "CH4/FB"), "{v}");
    // What does not fit is said.
    ok(
        &mut s,
        "board.copy_layout",
        json!({"from": "CH1", "to": ["CH2"], "step": {"x": 1_000_000, "y": 0}}),
    );
    let v = ok(
        &mut s,
        "board.copy_layout",
        json!({"from": "CH1", "to": ["CH2"], "step": {"x": 1_000_000, "y": 0}}),
    );
    assert!(
        !v["left_out"].as_array().unwrap().is_empty()
            && !v["overlaps"].as_array().unwrap().is_empty(),
        "{v}"
    );
    for (q, word) in [
        (json!({"from": "CH9"}), "CH1, CH2"),
        (json!({"from": "CH1", "to": ["CH1"]}), "CH2, CH3, CH4"),
    ] {
        let text = no(&mut s, "board.copy_layout", q);
        assert!(text.contains(word), "{text}");
    }
}

/// A sheet CH in one channel: R1 and R2 with the net HV between them and LV behind; on the board.
fn high_voltage() -> (Session, Value) {
    let mut s = Session::new(Project::default());
    ok(&mut s, "project.new", json!({}));
    let q = json!({"name": "CH", "at": at(20, 20)});
    let sheet = ok(&mut s, "schematic.sheet_add", q)["id"].clone();
    for (d, x) in [("R1", 0), ("R2", 20)] {
        let q = json!({"part": "R", "designator": d, "at": at(x, 0), "sheet": sheet});
        ok(&mut s, "schematic.place", q);
    }
    net(&mut s, "HV", &["R1.2".into(), "R2.1".into()]);
    net(&mut s, "LV", &["R2.2".into()]);
    (s, sheet)
}
fn count(s: &mut Session, sheet: &Value, n: u16) -> Vec<String> {
    let q = json!({"sheet": sheet, "channels": n});
    ok(s, "schematic.sheet_set", q);
    let out = ok(s, "board.update_from_schematic", json!({}));
    serde_json::from_value(out["changes"].clone()).unwrap()
}
fn held(s: &Session) -> Vec<Vec<&str>> {
    let classes = s.project().classes.values();
    classes
        .map(|c| c.nets.iter().map(|n| n.0.as_str()).collect())
        .collect()
}
fn scopes(s: &Session) -> BTreeSet<Vec<String>> {
    let rules = s.project().rules.values();
    rules
        .map(|r| match &r.scope {
            Scope::Net(n) => vec![n.0.clone()],
            Scope::Pair(a, b) => vec![a.0.clone(), b.0.clone()],
            _ => vec![],
        })
        .collect()
}
#[test]
fn classes_and_rules_hold_in_every_channel() {
    let (mut s, sheet) = high_voltage();
    count(&mut s, &sheet, 1);
    let limits = json!({"clearance": 3_000_000});
    let class = json!({"name": "HV", "nets": ["CH/HV"], "limits": limits});
    ok(&mut s, "class.set", class);
    let rule = |name: &str, scope: Value| json!({"name": name, "scope": scope, "limits": limits});
    ok(&mut s, "rule.set", rule("one", json!({"Net": "CH/HV"})));
    let two = json!({"Pair": ["CH/HV", "CH/LV"]});
    ok(&mut s, "rule.set", rule("two", two));
    let want = |n: u16| -> BTreeSet<Vec<String>> {
        let one = |k: u16| vec![format!("CH{k}/HV")];
        let two = |k: u16| vec![format!("CH{k}/HV"), format!("CH{k}/LV")];
        (1..=n).flat_map(|k| [one(k), two(k)]).collect()
    };
    // More, fewer and more again.
    for n in [3, 5, 2, 4] {
        let log = count(&mut s, &sheet, n);
        let all: Vec<String> = (1..=n).map(|k| format!("CH{k}/HV")).collect();
        assert_eq!(held(&s), [all], "{n}: {log:?}");
        assert_eq!(scopes(&s), want(n), "{n}: {log:?}");
        assert_eq!(s.project().rules.len(), 2 * usize::from(n));
        assert!(log.iter().any(|l| l.contains("Net class HV")), "{log:?}");
        assert!(log.iter().any(|l| l.contains("Rule ")), "{log:?}");
        assert!(count(&mut s, &sheet, n).is_empty(), "nothing is left to do");
    }
    count(&mut s, &sheet, 1);
    assert_eq!(held(&s), [["CH/HV"]]);
    assert_eq!(s.project().rules.len(), 2);

    // What was given to one channel only stays there, and the reply says so.
    count(&mut s, &sheet, 3);
    let q = json!({"name": "Odd", "nets": ["CH1/LV"], "limits": limits});
    let out = ok(&mut s, "class.set", q);
    let others = json!([["CH2/LV"], ["CH3/LV"]]);
    assert_eq!(out["not_in_other_channels"], others);
    count(&mut s, &sheet, 4);
    assert!(held(&s).contains(&vec!["CH1/LV"]), "{:?}", held(&s));
}
#[test]
fn a_class_from_before_the_first_board_reaches_every_channel() {
    let (mut s, sheet) = high_voltage();
    let q = json!({"name": "HV", "nets": ["CH/HV"], "limits": {"clearance": 3_000_000}});
    ok(&mut s, "class.set", q);
    count(&mut s, &sheet, 3);
    assert_eq!(held(&s), [["CH1/HV", "CH2/HV", "CH3/HV"]]);
}
#[test]
fn nets_without_a_name_and_nested_channels_keep_their_class() {
    let (mut s, sheet) = high_voltage();
    let q = json!({"name": "SUB", "at": at(80, 80), "parent": sheet});
    let sub = ok(&mut s, "schematic.sheet_add", q)["id"].clone();
    for (d, x) in [("R3", 0), ("R4", 20)] {
        let q = json!({"part": "R", "designator": d, "at": at(x, 0), "sheet": sub});
        ok(&mut s, "schematic.place", q);
    }
    let q = json!({"from": "R3.2", "to": "R4.1"});
    ok(&mut s, "schematic.connect", q);
    count(&mut s, &sheet, 1);
    let of = |s: &Session, d: &str| -> NetName {
        let all = s.project().board.as_ref().unwrap().footprints.values();
        let f = all
            .into_iter()
            .find(|f| f.designator.starts_with(d))
            .unwrap();
        f.nets["2"].clone()
    };
    let q = json!({"name": "HV", "nets": [of(&s, "R3")], "limits": {"clearance": 3_000_000}});
    ok(&mut s, "class.set", q);
    let mine = |s: &Session| -> BTreeSet<NetName> {
        let all = s.project().board.as_ref().unwrap().footprints.values();
        let all = all.filter(|f| f.designator.starts_with("R3"));
        all.map(|f| f.nets["2"].clone()).collect()
    };
    for (channels, subs) in [(2, 1), (2, 3), (3, 3), (3, 2), (1, 2)] {
        ok(
            &mut s,
            "schematic.sheet_set",
            json!({"sheet": sub, "channels": subs}),
        );
        count(&mut s, &sheet, channels);
        let nets = &s.project().classes.values().next().unwrap().nets;
        let nets: BTreeSet<NetName> = nets.iter().cloned().collect();
        assert_eq!(nets.len(), usize::from(channels * subs));
        assert_eq!(nets, mine(&s), "{channels} x {subs}");
    }
}
#[test]
fn stored_analyses_follow_their_source() {
    let (mut s, sheet) = high_voltage();
    let place = |s: &mut Session, d: &str, y: i64| {
        let q = json!({"part": "V", "designator": d, "at": at(0, y), "sheet": sheet});
        ok(s, "schematic.place", q);
    };
    place(&mut s, "V1", 80);
    place(&mut s, "V2", 40);
    let mut p = (**s.project()).clone();
    let output = "0".to_owned();
    let sweep = |source: &str| Analysis::DcSweep {
        source: source.into(),
        from: 0.0,
        to: 1.0,
        step: 0.5,
    };
    let noise = Analysis::Noise {
        output: output.clone(),
        source: "V1".into(),
        points_per_decade: 1,
        from_hz: 1.0,
        to_hz: 2.0,
    };
    let source = "V1".to_owned();
    let gain = Analysis::TransferFunction { output, source };
    p.analyses = (1..)
        .map(AnalysisId)
        .zip([sweep("v1"), noise, gain])
        .collect();
    let mut s = Session::new(p);
    let sources = |s: &Session| -> Vec<String> {
        let all = s.project().analyses.values();
        all.map(|a| match a {
            Analysis::DcSweep { source, .. }
            | Analysis::Noise { source, .. }
            | Analysis::TransferFunction { source, .. } => source.clone(),
            _ => String::new(),
        })
        .collect()
    };
    count(&mut s, &sheet, 2);
    assert_eq!(sources(&s), ["V1_CH1"; 3]);
    let mut p = (**s.project()).clone();
    p.analyses.insert(AnalysisId(1), sweep("V1_CH2"));
    let mut s = Session::new(p);
    ok(&mut s, "schematic.annotate", json!({"scope": "all"}));
    assert_eq!(sources(&s), ["V2_CH2", "V2_CH1", "V2_CH1"]);
}
#[test]
fn parts_without_a_number_stay_apart_in_a_channel() {
    let (s, sheet) = high_voltage();
    let mut p = (**s.project()).clone();
    for part in p.parts.values_mut() {
        part.units = vec![PartUnit::default(), PartUnit::default()];
    }
    for (n, y) in (1..).zip(p.sheets.values_mut().flat_map(|s| s.symbols.values_mut())) {
        (y.unit, y.designator) = (n, "R?".into());
    }
    let mut s = Session::new(p);
    count(&mut s, &sheet, 2);
    let b = s.project().board.as_ref().unwrap();
    let open = b.footprints.values().filter(|f| f.designator == "R?");
    assert_eq!(open.count(), 4);
}
#[test]
fn a_name_has_an_end() {
    let (mut s, sheet) = high_voltage();
    let long = "x".repeat(MAX_NAME + 1);
    for (id, q) in [
        ("schematic.sheet_set", json!({"sheet": sheet, "name": long})),
        ("schematic.net", json!({"name": long, "pins": ["R1.1"]})),
        (
            "schematic.set_field",
            json!({"id": "R1", "key": "designator", "value": long}),
        ),
    ] {
        let message = no(&mut s, id, q);
        assert!(message.contains("longer than"), "{id}: {message}");
    }
}
#[test]
fn a_repeated_port_has_one_net_in_each_channel_and_a_shared_one_has_none() {
    let (mut s, _) = channels();
    ok(&mut s, "board.update_from_schematic", json!({}));
    let mut others = |net: &str| {
        let q = json!({"name": net, "nets": [net], "limits": {"clearance": 1_000_000}});
        ok(&mut s, "class.set", q)["not_in_other_channels"].clone()
    };
    assert_eq!(others("IN1"), json!([["IN2"], ["IN3"], ["IN4"]]));
    assert_eq!(others("VPS"), Value::Null);
    assert_eq!(others("0"), Value::Null);
}
fn cell(s: &mut Session, name: &str) -> String {
    let csv = ok(s, "export.bom", json!({}))["csv"].clone();
    let csv = csv.as_str().unwrap().to_owned();
    let line = csv.lines().find(|l| l.contains(name));
    line.unwrap_or_else(|| panic!("{name}: {csv}")).to_owned()
}
#[test]
fn one_channel_differs_without_a_variant() {
    let (mut s, sheet) = channels();
    let drawn = s.project().sheets.clone();
    let q = json!({"symbols": ["R2_CH3"], "fields": {"value": "22k", "MPN": "X-3"}});
    ok(&mut s, "channel.assign", q);
    let q = json!({"symbols": ["C1_CH1"], "fitted": false});
    ok(&mut s, "channel.assign", q);
    assert_eq!(s.project().sheets, drawn, "the drawing stays");
    let line = cell(&mut s, "22k");
    assert!(line.contains("R2_CH3") && !line.contains("R2_CH1") && line.contains("X-3"));
    assert!(cell(&mut s, "C1_CH1").contains(",no"));
    assert!(!cell(&mut s, "C1_CH2").contains(",no"));
    let deck = ok(&mut s, "sim.deck", json!({}))["deck"].to_string();
    assert!(deck.contains("22k") && deck.contains("100k"), "{deck}");
    if cc_spice::version().is_some() {
        let v = figures(&mut s);
        assert!((v["v(out3)"] + 0.066).abs() < 1e-3, "{v:?}");
        assert!((v["v(out2)"] + 0.2).abs() < 1e-3, "{v:?}");
    }
    // An edit of the drawing says which channel keeps its own.
    let q = json!({"ids": ["R2"], "fields": {"value": "47k"}});
    let out = ok(&mut s, "schematic.set_fields", q);
    assert_eq!(out["different_in_channel"], json!(["R2_CH3"]));
    assert!(cell(&mut s, "R2_CH3").contains("22k") && cell(&mut s, "R2_CH4").contains("47k"));
    // A variant goes on top of it.
    let id = ok(&mut s, "variant.set", json!({"name": "V"}))["id"].clone();
    let q = json!({"id": id, "symbols": ["R2_CH3"], "fields": {"value": "1k"}});
    ok(&mut s, "variant.assign", q);
    let q = json!({"id": id, "symbols": ["C1_CH1"], "fitted": true});
    ok(&mut s, "variant.assign", q);
    ok(&mut s, "variant.activate", json!({"id": id}));
    assert!(cell(&mut s, "R2_CH3").contains("1k") && !cell(&mut s, "C1_CH1").contains(",no"));
    ok(&mut s, "variant.activate", json!({"id": null}));

    let dir = std::env::temp_dir().join(format!("cc-own-{}", std::process::id()));
    io::save(s.project(), &dir).unwrap();
    assert_eq!(io::load(&dir).unwrap(), **s.project());
    std::fs::remove_dir_all(&dir).unwrap();

    // The value of the drawing is no difference.
    let q = json!({"symbols": ["R2_CH3"], "fields": {"value": "47k", "MPN": null}});
    ok(&mut s, "channel.assign", q);
    let q = json!({"symbols": ["C1_CH1"], "fitted": true});
    ok(&mut s, "channel.assign", q);
    assert!(s.project().channels.is_empty());
    // It goes with its channel, and into the drawing when only that channel is left.
    for d in ["R1_CH1", "R1_CH3"] {
        let q = json!({"symbols": [d], "fields": {"value": "5k"}});
        ok(&mut s, "channel.assign", q);
    }
    let q = json!({"sheet": sheet, "channels": 2});
    ok(&mut s, "schematic.sheet_set", q);
    assert_eq!(s.project().channels.len(), 1);
    let q = json!({"sheet": sheet, "channels": 1});
    ok(&mut s, "schematic.sheet_set", q);
    assert!(s.project().channels.is_empty());
    assert!(cell(&mut s, "R1").contains("5k"));
    ok(&mut s, "edit.undo", json!({}));
    for q in [
        json!({"symbols": ["R1_CH1"], "fields": {"designator": "R9"}}),
        json!({"symbols": ["R1"], "fields": {"value": "1"}}),
        json!({"symbols": ["V1"], "fields": {"value": "1"}}),
        json!({"symbols": ["R1_CH1"]}),
    ] {
        no(&mut s, "channel.assign", q);
    }
}
type Unchanged = (
    BTreeSet<Vec<String>>,
    String,
    Vec<(FootprintId, String, Pt)>,
    usize,
    usize,
);
/// What a separated channel must not change: the net list by name, the parts list, and the board.
fn whole(s: &mut Session) -> Unchanged {
    let bom = ok(s, "export.bom", json!({}))["csv"].to_string();
    let nets = netlist(s);
    let b = s.project().board.as_ref().unwrap();
    let parts = b.footprints.iter();
    let parts = parts
        .map(|(k, f)| (*k, f.designator.clone(), f.at))
        .collect();
    (nets, bom, parts, b.tracks.len(), cc_net::ratsnest(b).len())
}
#[test]
fn a_channel_gets_a_sheet_of_its_own_and_the_board_stays() {
    let (mut s, sheet) = channels();
    ok(&mut s, "board.update_from_schematic", json!({}));
    let q = json!({"symbols": ["R2_CH2"], "fields": {"value": "22k"}});
    ok(&mut s, "channel.assign", q);
    ok(
        &mut s,
        "board.outline",
        json!({"width": 100_000_000, "height": 80_000_000}),
    );
    for (name, x) in [("U1", 15.0), ("R1", 8.0), ("R2", 24.0), ("C1", 30.0)] {
        for (n, y) in [(1, 15.0), (2, 35.0)] {
            let q = json!({"id": format!("{name}_CH{n}"), "to": Pt::mm(x, y)});
            ok(&mut s, "board.move", q);
        }
    }
    let q = json!({"nets": ["CH2/FB", "OUT2", "CH1/FB"]});
    ok(&mut s, "route.auto", q);
    let before = whole(&mut s);
    assert!(before.3 > 0);
    for (name, left) in [("CH2", 3), ("CH1", 2), ("CH4", 1)] {
        let old = s.project().clone();
        let out = ok(&mut s, "channel.separate", json!({"channel": name}));
        assert_eq!(out["name"], name);
        assert_eq!(whole(&mut s), before, "{name}");
        let again = ok(&mut s, "board.update_from_schematic", json!({}));
        assert_eq!(again["changes"], json!([]), "{name}");
        let uses = s.project().uses();
        assert_eq!(uses.iter().filter(|u| u.drawing == sheet).count(), left);
        ok(&mut s, "edit.undo", json!({}));
        assert_eq!(**s.project(), *old);
        ok(&mut s, "edit.redo", json!({}));
        let errors = ok(&mut s, "erc.run", json!({}))["findings"].clone();
        let errors = errors.as_array().unwrap().iter();
        assert_eq!(errors.filter(|f| f["severity"] == "Error").count(), 0);
    }
    assert!(s.project().channels.is_empty());
    let text = no(&mut s, "channel.separate", json!({"channel": "CH3"}));
    assert!(text.contains("only channel"), "{text}");
    // It is alone now: an edit of it reaches nothing else.
    let q = json!({"ids": ["R2_CH4"], "fields": {"value": "9k"}});
    ok(&mut s, "schematic.set_fields", q);
    let line = cell(&mut s, "9k");
    assert!(line.contains("R2_CH4") && !line.contains("CH3"), "{line}");
    let text = no(&mut s, "channel.separate", json!({"channel": "XX"}));
    assert!(text.contains("CH3"), "{text}");
}
/// Random designs of sheets in sheets, repeated and used again, taken apart one by one.
#[test]
fn random_designs_are_taken_apart_without_a_change() {
    let mut seed = 11u64;
    let mut random = |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 33) % n) as i64
    };
    let (mut done, mut refused) = (0, BTreeMap::<String, usize>::new());
    for round in 0..12 {
        let mut s = Session::new(Project::default());
        ok(&mut s, "project.new", json!({}));
        let root = json!(s.project().root);
        let mut parts = 0;
        let mut fill = |s: &mut Session, sheet: &Value| {
            for net in ["A", "B", "C", "A"] {
                parts += 1;
                let name = format!("R{parts}");
                let q = json!({"part": "R", "designator": name, "value": "1k",
                    "at": at(100 + 20 * parts, 60), "sheet": sheet});
                ok(s, "schematic.place", q);
                ok(
                    s,
                    "schematic.net",
                    json!({"name": net, "pins": [format!("{name}.1")]}),
                );
                let q = json!({"name": "GND", "pins": [format!("{name}.2")]});
                ok(s, "schematic.net", q);
            }
        };
        fill(&mut s, &root);
        let mut sheets = vec![root];
        let mut y = 0;
        for k in 0..3 {
            let up = sheets[random(sheets.len() as u64) as usize].clone();
            y += 30;
            let q =
                json!({"name": format!("S{k}"), "at": at(0, y), "size": at(20, 20), "parent": up});
            let id = ok(&mut s, "schematic.sheet_add", q)["id"].clone();
            fill(&mut s, &id);
            let mut boxes = vec![(id.clone(), up)];
            if random(2) == 0 {
                // The same drawing on another sheet; one inside itself is refused.
                let up = sheets[random(sheets.len() as u64) as usize].clone();
                y += 30;
                let q = json!({"name": format!("T{k}"), "at": at(0, y), "size": at(20, 20), "parent": up, "same_as": id});
                boxes.push((ok(&mut s, "schematic.sheet_add", q)["id"].clone(), up));
            }
            for (id, up) in boxes {
                let n = [1, 1, 2, 3][random(4) as usize];
                let q = json!({"sheet": id, "channels": n});
                ok(&mut s, "schematic.sheet_set", q);
                let p = s.project();
                let own: SheetId = serde_json::from_value(id.clone()).unwrap();
                let mut all = p.sheets.values().flat_map(|x| &x.children);
                let top = all.find(|c| c.sheet == own).unwrap().at;
                let top = top.y.0 / 1_270_000;
                for (i, name) in ["A", "B"].iter().enumerate() {
                    let bus = n > 1 && random(2) == 0;
                    let port = if bus {
                        format!("Repeat({name})")
                    } else {
                        (*name).into()
                    };
                    let to = at(0, top + 3 + 5 * i as i64);
                    let q = json!({"sheet": id, "name": port, "at": to});
                    ok(&mut s, "schematic.sheet_port", q);
                    let wire = if bus {
                        format!("{name}[1..{n}]")
                    } else {
                        ["A", "B", "C", ""][random(4) as usize].into()
                    };
                    let q = json!({"sheet": up, "net_name": wire,
                        "path": [to, at(-10, top + 3 + 5 * i as i64)]});
                    ok(&mut s, "schematic.wire", q);
                }
            }
            sheets.push(id);
        }
        ok(&mut s, "board.update_from_schematic", json!({}));
        let names: Vec<String> = {
            let flat = s.project().expanded().into_owned();
            let all = flat.symbols().map(|x| x.1.designator.clone());
            all.filter(|d| d.starts_with('R') && d.contains('_'))
                .collect()
        };
        for d in names.iter().step_by(3) {
            let q = json!({"symbols": [d], "fields": {"value": format!("{}k", 2 + random(5))}});
            ok(&mut s, "channel.assign", q);
        }
        let before = whole(&mut s);
        let mut open = true;
        while open {
            open = false;
            let uses = s.project().uses();
            for u in uses.iter().filter(|u| !u.suffix.is_empty()) {
                match s.execute("channel.separate", &json!({"channel": u.name})) {
                    Ok(_) => {
                        assert_eq!(whole(&mut s), before, "{round} {}", u.name);
                        io::check_tree(s.project()).unwrap();
                        done += 1;
                        open = true;
                        break;
                    }
                    Err(e) => {
                        let known = ["is inside", "only channel", "without a wire", "would lose"];
                        let why = known.iter().find(|w| e.message.contains(**w));
                        let why =
                            why.unwrap_or_else(|| panic!("{round} {}: {}", u.name, e.message));
                        *refused.entry(why.to_string()).or_default() += 1;
                    }
                }
            }
        }
    }
    println!("{done} {refused:?}");
    assert!(done > 30, "{done} {refused:?}");
}
#[test]
fn a_class_on_the_outer_net_of_one_use_names_that_of_the_other() {
    let (mut s, sheet) = high_voltage();
    let q = json!({"name": "CH B", "at": at(60, 20), "same_as": sheet});
    let other = ok(&mut s, "schematic.sheet_add", q)["id"].clone();
    for (id, x, wire) in [(&sheet, 20, "VIN1"), (&other, 60, "VIN2")] {
        let q = json!({"sheet": id, "name": "HV", "at": at(x, 25)});
        ok(&mut s, "schematic.sheet_port", q);
        let q = json!({"path": [at(x, 25), at(x - 10, 25)], "net_name": wire});
        ok(&mut s, "schematic.wire", q);
    }
    let q = json!({"name": "In", "nets": ["VIN1"], "limits": {"clearance": 1_000_000}});
    let out = ok(&mut s, "class.set", q);
    assert_eq!(out["not_in_other_channels"], json!([["VIN2"]]));
    let id = &out["id"];
    let q = json!({"id": id, "name": "In", "nets": ["VIN1", "VIN2"], "limits": {"clearance": 1_000_000}});
    assert_eq!(
        ok(&mut s, "class.set", q)["not_in_other_channels"],
        Value::Null
    );
}
