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
