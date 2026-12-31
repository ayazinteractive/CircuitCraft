//! Channels, separated ones and harnesses under every kind of edit: a net changes only if the reply says so.
use super::*;
use crate::Session;
use std::collections::HashMap;

fn ok(s: &mut Session, id: &str, v: Value) -> Value {
    s.execute(id, &v)
        .unwrap_or_else(|e| panic!("{id} {v}: {e:?}"))
}
fn no(s: &mut Session, id: &str, v: Value) -> String {
    let before = s.project().clone();
    let e = s.execute(id, &v).expect_err(&format!("{id} {v}"));
    assert!(Arc::ptr_eq(&before, s.project()));
    e.message
}
fn at(x: i64, y: i64) -> Pt {
    Pt::new(x * 1_270_000, y * 1_270_000)
}
/// CH holds R1 from IN to MID and R2 from MID to OUT, MID by two labels; IN leads out to R10n on the root sheet.
fn fixture(n: u16) -> (Session, Value) {
    let mut s = Session::new(Project::default());
    ok(&mut s, "project.new", json!({}));
    let q = json!({"name": "CH", "at": at(20, 20), "size": at(20, 20)});
    let ch = ok(&mut s, "schematic.sheet_add", q)["id"].clone();
    for (d, x) in [("R1", 10), ("R2", 40)] {
        let q = json!({"part": "R", "designator": d, "value": "10k", "at": at(x, 40), "rot": 90_000, "sheet": ch});
        ok(&mut s, "schematic.place", q);
    }
    for (net, pin) in [
        ("IN", "R1.1"),
        ("MID", "R1.2"),
        ("MID", "R2.1"),
        ("OUT", "R2.2"),
    ] {
        ok(&mut s, "schematic.net", json!({"name": net, "pins": [pin]}));
    }
    ok(
        &mut s,
        "schematic.sheet_set",
        json!({"sheet": ch, "channels": n}),
    );
    let q = json!({"sheet": ch, "name": "Repeat(IN)", "at": at(20, 25)});
    ok(&mut s, "schematic.sheet_port", q);
    let q = json!({"path": [at(20, 25), at(0, 25)], "net_name": format!("IN[1..{n}]")});
    ok(&mut s, "schematic.wire", q);
    for k in 1..=n {
        let d = format!("R{}", 10 + k);
        let q = json!({"part": "R", "designator": d, "value": "1k", "at": at(-20 * i64::from(k), 60), "rot": 90_000});
        ok(&mut s, "schematic.place", q);
        let q = json!({"name": format!("IN{k}"), "pins": [format!("{d}.1")]});
        ok(&mut s, "schematic.net", q);
    }
    (s, ch)
}
fn separate(s: &mut Session, name: &str) -> Value {
    ok(s, "channel.separate", json!({"channel": name}))["sheet"].clone()
}
/// The net of every pin by its name, such as U1_CH2.6.
fn nets(s: &Session) -> HashMap<String, String> {
    let flat = s.project().expanded().into_owned();
    let names: HashMap<SymbolId, String> = flat
        .symbols()
        .map(|(k, y)| (k, y.designator.clone()))
        .collect();
    let mut out = HashMap::new();
    for n in cc_net::extract(&flat).0 {
        for (_, r) in n.pins {
            out.insert(format!("{}.{}", names[&r.symbol], r.pin), n.name.0.clone());
        }
    }
    out
}
fn wire(s: &Session, sheet: &Value, label: &str) -> WireId {
    let id: SheetId = serde_json::from_value(sheet.clone()).unwrap();
    let wires = &s.project().sheets[&id].wires;
    let found = wires
        .iter()
        .find(|w| w.1.net_name.as_deref() == Some(label));
    *found.unwrap().0
}
#[test]
fn a_wire_in_the_drawing_joins_no_foreign_net_after_a_separation() {
    let (mut s, ch) = fixture(3);
    separate(&mut s, "CH1");
    // Pins so close that hardly any wire gets through.
    let place = |i: i64| at(10 + 3 * (i % 8), 60 + 5 * (i / 8));
    for i in 0..32 {
        let d = format!("R{}", i + 103);
        let q = json!({"part": "R", "designator": d, "value": "1k", "at": place(i), "sheet": ch});
        ok(&mut s, "schematic.place", q);
    }
    let mut done = 0;
    let mut refused = 0;
    for i in 0..60 {
        let (a, b) = (103 + i * 7 % 32, 103 + (i * 11 + 5) % 32);
        let (a, b) = (
            format!("R{a}.{}", 1 + i % 2),
            format!("R{b}.{}", 1 + i / 2 % 2),
        );
        let (a, b) = (a.as_str(), b.as_str());
        let before = nets(&s);
        if s.execute("schematic.connect", &json!({"from": a, "to": b}))
            .is_err()
        {
            refused += 1;
            continue;
        }
        done += 1;
        let after = nets(&s);
        for k in ["CH2", "CH3"] {
            let pin = |p: &str| p.replace('.', &format!("_{k}."));
            let own = [&before[&pin(a)], &before[&pin(b)]];
            let all = after.iter().filter(|x| *x.1 == after[&pin(a)]);
            for (p, _) in all {
                assert!(own.contains(&&before[p]), "{a} {b}: {p}");
            }
        }
    }
    assert!(done > 5 && refused > 5, "{done} {refused}");
}
#[test]
fn a_rename_reaches_every_label_of_the_channels_that_are_left() {
    for separated in [false, true] {
        let (mut s, ch) = fixture(3);
        if separated {
            separate(&mut s, "CH1");
        }
        let q = json!({"sheet": ch, "wire": wire(&s, &ch, "MID"), "name": "FB"});
        let out = ok(&mut s, "net.rename", q);
        assert_eq!(out, json!({}));
        let n = nets(&s);
        assert_eq!(n["R1_CH2.2"], "CH2/FB");
        assert_eq!(n["R1_CH2.2"], n["R2_CH2.1"]);
        assert_ne!(n["R1_CH2.2"], n["R1_CH3.2"]);
        // A name that is there already joins, and says so.
        let q = json!({"sheet": ch, "wire": wire(&s, &ch, "FB"), "name": "OUT"});
        let out = ok(&mut s, "net.rename", q)["joined"].to_string();
        assert!(out.contains("CH2/FB") && out.contains("CH3/OUT"), "{out}");
    }
}
#[test]
fn turning_and_swapping_stay_loud_after_a_separation() {
    let (mut s, ch) = fixture(3);
    separate(&mut s, "CH1");
    // R3 sits with its pin on that of R2.
    let q = json!({"part": "R", "designator": "R3", "value": "1k", "at": at(44, 40), "rot": 90_000, "sheet": ch});
    ok(&mut s, "schematic.place", q);
    let n = nets(&s);
    assert_eq!(n["R2_CH2.2"], n["R3_CH2.1"]);
    let out = ok(
        &mut s,
        "schematic.move",
        json!({"id": "R3", "to": at(44, 80)}),
    );
    let text = out["disconnected"].to_string();
    assert!(
        text.contains("R3_CH2.1 from net CH2/OUT") && text.contains("CH3/OUT"),
        "{out}"
    );
    ok(&mut s, "edit.undo", json!({}));
    for direct in [false, true] {
        let (mut s, ch) = fixture(3);
        separate(&mut s, "CH1");
        if direct {
            // Without labels: the net lives in a wire to R2.
            for _ in 0..2 {
                let id = wire(&s, &ch, "MID");
                ok(
                    &mut s,
                    "edit.delete",
                    json!({"items": [{"Wire": [ch, id]}]}),
                );
            }
            ok(
                &mut s,
                "schematic.connect",
                json!({"from": "R1.2", "to": "R2.1"}),
            );
        }
        let q = json!({"symbols": ["R1_CH2"], "fields": {"value": "3k"}});
        ok(&mut s, "channel.assign", q);
        let q = json!({"id": "R1", "part": "C", "nets": {"1": "IN", "2": "MID"}});
        let given = if direct {
            json!({"id": "R1", "part": "C"})
        } else {
            q
        };
        let old = nets(&s);
        let out = ok(&mut s, "schematic.swap", given);
        let now = nets(&s);
        for (k, v) in &old {
            if !k.starts_with("R1_CH2") && !k.starts_with("R1_CH3") {
                let same = |a: &HashMap<String, String>, n: &String| {
                    let own = a.iter().filter(|x| x.1 == n && old.contains_key(x.0));
                    own.filter(|x| !x.0.starts_with("R1_"))
                        .map(|x| x.0.clone())
                        .collect::<BTreeSet<_>>()
                };
                assert_eq!(same(&old, v), same(&now, &now[k]), "{k}");
            }
        }
        assert_eq!(out["own_values_lost"], json!(["R1_CH2"]));
        let kept = now["R1_CH2.2"] == now["R2_CH2.1"];
        assert!(kept || out.get("open_pins").is_some(), "{out}");
        assert!(kept || !direct || out["open_pins"].as_array().unwrap().len() == 2);
    }
}
#[test]
fn channels_come_and_go_beside_a_separated_one() {
    let (mut s, ch) = fixture(4);
    ok(&mut s, "board.update_from_schematic", json!({}));
    let bom = |s: &mut Session| ok(s, "export.bom", json!({}))["csv"].to_string();
    let before = (nets(&s), bom(&mut s));
    let sheet = separate(&mut s, "CH3");
    let set = |s: &mut Session, n: u16| {
        ok(
            s,
            "schematic.sheet_set",
            json!({"sheet": ch, "channels": n}),
        )
    };
    set(&mut s, 2);
    let out = set(&mut s, 4);
    assert_eq!(out["on_their_own"], json!(["CH3"]));
    io::check_tree(s.project()).unwrap();
    assert_eq!((nets(&s), bom(&mut s)), before);
    ok(&mut s, "board.update_from_schematic", json!({}));
    let parts = s.project().board.as_ref().unwrap().footprints.len();
    assert_eq!(parts, 12, "8 in the channels, 4 outside");
    // The separated sheet is deleted: its place in the box is free again.
    let root = s.project().root;
    ok(
        &mut s,
        "edit.delete",
        json!({"items": [{"Sheet": [root, sheet]}]}),
    );
    assert!(!nets(&s).contains_key("R1_CH3.1"));
    assert_eq!(set(&mut s, 4), json!({}));
    assert!(nets(&s).contains_key("R1_CH3.1"));
    // The last channel is not thrown away for another one.
    let (mut s, ch) = fixture(2);
    separate(&mut s, "CH1");
    let text = no(
        &mut s,
        "schematic.sheet_set",
        json!({"sheet": ch, "channels": 1}),
    );
    assert!(text.contains("CH2") && !text.contains("CH1"), "{text}");
    // Two sheets with one id, as a file could hold them.
    let mut p = (**s.project()).clone();
    let id = p.uses().iter().find(|u| u.name == "CH2").unwrap().id;
    p.sheets.insert(
        id,
        Sheet {
            name: "X".into(),
            ..Default::default()
        },
    );
    let mut twin = p.sheets[&p.root].children[0].clone();
    twin.sheet = id;
    twin.repeat = 0;
    let root = p.root;
    p.sheets.get_mut(&root).unwrap().children.push(twin);
    assert!(io::check_tree(&p).unwrap_err().contains("same id"));
}
#[test]
fn a_port_that_lands_on_another_wire_is_said() {
    let (mut s, ch) = fixture(2);
    let q = json!({"sheet": ch, "name": "OUT", "at": at(40, 30)});
    ok(&mut s, "schematic.sheet_port", q);
    let q = json!({"path": [at(50, 20), at(50, 40)], "net_name": "FAR"});
    ok(&mut s, "schematic.wire", q);
    let out = ok(
        &mut s,
        "schematic.sheet_set",
        json!({"sheet": ch, "size": at(30, 20)}),
    );
    let text = out["joined"].to_string();
    assert!(text.contains("FAR") && text.contains("OUT"), "{out}");
}
#[test]
fn a_harness_says_what_it_joins_and_cuts() {
    let mut s = Session::new(Project::default());
    ok(&mut s, "project.new", json!({}));
    ok(
        &mut s,
        "harness.set",
        json!({"name": "SPI", "members": ["SCK", "CS"]}),
    );
    let ch = ok(
        &mut s,
        "schematic.sheet_add",
        json!({"name": "CH", "at": at(20, 20)}),
    )["id"]
        .clone();
    for (d, sheet, net) in [("R1", Some(&ch), "A.CS"), ("R2", None, "B.CS")] {
        let q =
            json!({"part": "R", "designator": d, "value": "1k", "at": at(60, 60), "sheet": sheet});
        ok(&mut s, "schematic.place", q);
        ok(
            &mut s,
            "schematic.net",
            json!({"name": net, "pins": [format!("{d}.1")]}),
        );
    }
    ok(
        &mut s,
        "schematic.sheet_port",
        json!({"sheet": ch, "name": "A{SPI}", "at": at(20, 25)}),
    );
    ok(
        &mut s,
        "schematic.wire",
        json!({"path": [at(20, 25), at(0, 25)], "net_name": "B{SPI}"}),
    );
    assert_eq!(nets(&s)["R1.1"], nets(&s)["R2.1"]);
    let set = |list: &[&str]| json!({"name": "SPI", "members": list});
    let out = ok(&mut s, "harness.set", set(&["SCK"]));
    assert!(out["disconnected"].to_string().contains("B.CS"), "{out}");
    let out = ok(&mut s, "harness.set", set(&["CS", "SCK"]));
    assert_eq!(out["joined"].as_array().unwrap().len(), 2, "{out}");
    // A signal of a group is no name for a new harness.
    ok(
        &mut s,
        "schematic.wire",
        json!({"path": [at(0, 0), at(9, 0)], "net_name": "{IRQ RST}"}),
    );
    let text = no(
        &mut s,
        "harness.set",
        json!({"name": "IRQ", "members": ["X"]}),
    );
    assert!(text.contains("{IRQ RST}"), "{text}");
}
#[test]
fn a_copy_has_everything_the_box_has() {
    let (mut s, ch) = fixture(4);
    ok(
        &mut s,
        "harness.set",
        json!({"name": "BUS", "members": ["A", "B"]}),
    );
    ok(
        &mut s,
        "schematic.wire",
        json!({"path": [at(0, 0), at(9, 0)], "net_name": "X{BUS}", "sheet": ch}),
    );
    separate(&mut s, "CH3");
    for (d, v) in [("R1_CH2", "2k"), ("R2_CH4", "4k")] {
        ok(
            &mut s,
            "channel.assign",
            json!({"symbols": [d], "fields": {"value": v}}),
        );
    }
    let root = s.project().root;
    let items = json!([{"Sheet": [root, ch]}]);
    let clip = ok(&mut s, "edit.copy", json!({"items": items}))["clip"].clone();
    let check = |s: &mut Session, sheet: Option<Value>| {
        let own = |v: &str| {
            let flat = s.project().expanded();
            flat.symbols()
                .filter(|x| x.1.fields.get("value").is_some_and(|x| x == v))
                .count()
        };
        assert_eq!(
            (own("2k"), own("4k")),
            if sheet.is_some() { (2, 2) } else { (1, 1) }
        );
        let p = s.project();
        let copy = p.sheets[&p.root].children.last().unwrap().sheet;
        assert_eq!(p.sheets[&copy].apart, [3]);
        assert_eq!(p.harnesses["BUS"], "A B");
    };
    ok(
        &mut s,
        "edit.duplicate",
        json!({"items": items, "by": at(60, 0)}),
    );
    check(&mut s, Some(ch.clone()));
    let mut other = Session::new(Project::default());
    ok(&mut other, "project.new", json!({}));
    ok(
        &mut other,
        "edit.paste",
        json!({"clip": clip, "at": at(0, 0)}),
    );
    check(&mut other, None);
    // Another harness of that name, or a signal, stops the paste.
    for (id, q) in [
        ("harness.set", json!({"name": "BUS", "members": ["Z"]})),
        (
            "schematic.wire",
            json!({"path": [at(0, 0), at(9, 0)], "net_name": "{BUS C}"}),
        ),
    ] {
        let mut other = Session::new(Project::default());
        ok(&mut other, "project.new", json!({}));
        ok(&mut other, id, q);
        let text = no(
            &mut other,
            "edit.paste",
            json!({"clip": clip, "at": at(0, 0)}),
        );
        assert!(text.contains("BUS"), "{text}");
    }
    // A part copied within the drawing takes what each channel has of it.
    let p = s.project();
    let sheet: SheetId = serde_json::from_value(ch.clone()).unwrap();
    let r1 = p.sheets[&sheet]
        .symbols
        .iter()
        .find(|x| x.1.designator == "R1")
        .unwrap()
        .0;
    let q = json!({"items": [{"Symbol": [ch, r1]}], "by": at(0, 30)});
    ok(&mut s, "edit.duplicate", q);
    let flat = s.project().expanded();
    let all = flat
        .symbols()
        .filter(|x| x.1.fields.get("value").is_some_and(|x| x == "2k"));
    let names: BTreeSet<&str> = all.map(|x| x.1.designator.as_str()).collect();
    assert_eq!(
        names.iter().filter(|n| n.ends_with("_CH2")).count(),
        2,
        "{names:?}"
    );
}
#[test]
fn an_own_part_number_counts_under_every_name() {
    for (drawn, own, later) in [
        ("MPN", "Part number", false),
        ("Part number", "MPN", false),
        ("MPN", "Part number", true),
    ] {
        let (mut s, _) = fixture(2);
        let draw = json!({"ids": ["R1"], "fields": {drawn: "OLD"}});
        if !later {
            ok(&mut s, "schematic.set_fields", draw.clone());
        }
        ok(
            &mut s,
            "channel.assign",
            json!({"symbols": ["R1_CH2"], "fields": {own: "NEW"}}),
        );
        if later {
            let out = ok(&mut s, "schematic.set_fields", draw);
            assert_eq!(out["different_in_channel"], json!(["R1_CH2"]));
        }
        let csv = ok(&mut s, "export.bom", json!({}))["csv"]
            .as_str()
            .unwrap()
            .to_owned();
        let line = |w: &str| csv.lines().find(|l| l.contains(w)).unwrap().to_owned();
        assert!(
            line("R1_CH2").contains("NEW") && line("R1_CH1").contains("OLD"),
            "{csv}"
        );
        // The text of the drawing takes it back.
        ok(
            &mut s,
            "channel.assign",
            json!({"symbols": ["R1_CH2"], "fields": {own: "OLD"}}),
        );
        assert!(s.project().channels.is_empty());
    }
}
#[test]
fn replace_reaches_the_values_of_single_channels() {
    let (mut s, _) = fixture(2);
    ok(
        &mut s,
        "channel.assign",
        json!({"symbols": ["R1_CH2"], "fields": {"value": "33k"}}),
    );
    let q = json!({"find": "33k", "with": "47k", "key": "value"});
    assert_eq!(ok(&mut s, "schematic.replace", q)["count"], 1);
    assert_eq!(
        s.project().channels.values().next().unwrap()["value"],
        "47k"
    );
}
/// Every edit in any order: which pins are together changes only as the reply says.
#[test]
fn no_random_edit_changes_a_net_without_saying_so() {
    let mut seed = 21u64;
    let mut random = |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 33) % n) as i64
    };
    let mut done: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let rounds = std::env::var("CC_ROUNDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(12);
    for round in 0..rounds {
        let (mut s, ch) = fixture(2 + random(3) as u16);
        // Every other drawing is crowded.
        for i in 0..round % 2 * 12 {
            let q = json!({"part": "R", "designator": format!("R{}", 21 + i), "value": "1k",
                "at": at(14 + 3 * (i % 6), 46 + 5 * (i / 6)), "sheet": ch});
            ok(&mut s, "schematic.place", q);
        }
        for _ in 0..16 {
            let p = s.project().clone();
            let own: Vec<SheetId> = (p.sheets.iter())
                .filter(|x| *x.0 != p.root && x.1.same_as.is_none())
                .map(|x| *x.0)
                .collect();
            let sheet = own[random(own.len() as u64) as usize];
            let drawn = &p.sheets[&sheet];
            let ids: Vec<SymbolId> = drawn.symbols.keys().copied().collect();
            let mut id = || ids[random(ids.len() as u64) as usize];
            let (a, b) = (id(), id());
            let pin = |k: SymbolId, n: i64| format!("{}.{}", drawn.symbols[&k].designator, n);
            let (x, y) = (random(60), random(60));
            let (command, q) = match random(11) {
                0 => (
                    "schematic.connect",
                    json!({"from": pin(a, 1 + x % 2), "to": pin(b, 1 + y % 2)}),
                ),
                1 if !drawn.wires.is_empty() => {
                    let all: Vec<_> = drawn.wires.keys().collect();
                    let w = all[random(all.len() as u64) as usize];
                    let name = ["MID", "OUT", "FB", "Q", ""][random(5) as usize];
                    (
                        "net.rename",
                        json!({"sheet": sheet, "wire": w, "name": name}),
                    )
                }
                2 => (
                    "schematic.swap",
                    json!({"id": a, "part": (["C", "R", "L"][random(3) as usize])}),
                ),
                3 => ("schematic.rotate", json!({"id": a})),
                4 => ("schematic.move", json!({"id": a, "to": at(x, y)})),
                5 => (
                    "schematic.sheet_set",
                    json!({"sheet": ch, "channels": 1 + random(5)}),
                ),
                6 => {
                    let uses = p.uses();
                    let all: Vec<&Use> = uses.iter().filter(|u| !u.suffix.is_empty()).collect();
                    if all.is_empty() {
                        continue;
                    }
                    (
                        "channel.separate",
                        json!({"channel": all[random(all.len() as u64) as usize].name}),
                    )
                }
                7 => {
                    let items: Vec<Item> = (drawn.wires.keys().map(|w| Item::Wire(sheet, *w)))
                        .chain([Item::Symbol(sheet, a)])
                        .filter(|_| random(3) > 0)
                        .collect();
                    if items.is_empty() {
                        continue;
                    }
                    (
                        "edit.duplicate",
                        json!({"items": items, "by": at(random(40), random(40))}),
                    )
                }
                8 => {
                    let boxes: Vec<&SheetRef> = p.sheets[&p.root].children.iter().collect();
                    let c = boxes[random(boxes.len() as u64) as usize].sheet;
                    (
                        "schematic.sheet_set",
                        json!({"sheet": c, "size": at(20 + random(12), 20 + random(12))}),
                    )
                }
                9 => (
                    "edit.tidy",
                    json!({"items": ids.iter().map(|k| Item::Symbol(sheet, *k)).collect::<Vec<_>>()}),
                ),
                _ => (
                    "schematic.replace",
                    json!({"find": "MID", "with": "OUT", "key": "net_name"}),
                ),
            };
            let before = nets(&s);
            let count = done.entry(command).or_default();
            let Ok(out) = s.execute(command, &q) else {
                count.1 += 1;
                continue;
            };
            count.0 += 1;
            io::check_tree(s.project()).unwrap();
            let after = nets(&s);
            // A swapped part is another one, and a channel that is gone has no nets.
            let swapped = drawn.symbols[&a].designator.clone() + "_";
            let whole = drawn.symbols[&a].designator.clone() + ".";
            let there = |p: &&String| {
                let new = command == "schematic.swap"
                    && (p.starts_with(&swapped) || p.starts_with(&whole));
                !new && before.contains_key(*p) && after.contains_key(*p)
            };
            let list = |k: &str| -> Vec<String> {
                serde_json::from_value(out[k].clone()).unwrap_or_default()
            };
            let (joined, cut) = (list("joined"), list("disconnected"));
            let pins: Vec<&String> = before.keys().filter(there).collect();
            let mut now: BTreeMap<&String, BTreeSet<&String>> = BTreeMap::new();
            let mut was: BTreeMap<&String, BTreeSet<&String>> = BTreeMap::new();
            for p in pins {
                now.entry(&after[p]).or_default().insert(&before[p]);
                was.entry(&before[p]).or_default().insert(&after[p]);
            }
            let said = |n: &String| joined.contains(n);
            // `connect` is asked to join; a loose pin of it is not worth a word.
            let open = |n: &String| {
                command == "schematic.connect" && before.values().filter(|x| *x == n).count() < 2
            };
            for (n, from) in now.iter().filter(|x| x.1.len() > 1) {
                if command == "schematic.connect" {
                    // The path is the program's own choice: only the nets of the two pins may meet, in every channel.
                    let ends = [&q["from"], &q["to"]]
                        .map(|x| x.as_str().unwrap().split_once('.').unwrap());
                    let mine = |p: &str| {
                        let (d, k) = p.rsplit_once('.').unwrap();
                        let own = |e: &(&str, &str)| {
                            e.1 == k && (e.0 == d || d.starts_with(&format!("{}_", e.0)))
                        };
                        ends.iter().any(own)
                    };
                    let asked: BTreeSet<&String> =
                        before.iter().filter(|x| mine(x.0)).map(|x| x.1).collect();
                    assert!(from.is_subset(&asked), "{round} {q}: {from:?} are {n}");
                }
                let quiet: Vec<_> = from.iter().filter(|n| !said(n) && !open(n)).collect();
                let all = quiet.is_empty()
                    || (quiet.len() == 1
                        && joined.is_empty()
                        && from.iter().all(|n| open(n) || quiet.contains(&n)));
                assert!(all, "{round} {command} {q}: {from:?} are {n}, but {out}");
            }
            for (n, to) in was.iter().filter(|x| x.1.len() > 1) {
                let told = cut.iter().any(|c| c.ends_with(&format!("from net {n}")));
                assert!(told, "{round} {command} {q}: {n} is now {to:?}, but {out}");
            }
        }
    }
    println!("succeeded and refused: {done:?}");
    assert!(done.values().all(|x| x.0 > 0), "{done:?}");
}
