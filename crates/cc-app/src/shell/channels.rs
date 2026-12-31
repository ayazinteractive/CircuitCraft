//! A sheet used several times, by hand.
use super::drive::User;
use cc_model::*;
use egui::Key;
use serde_json::{Value, json};

fn ok(u: &mut User, id: &str, v: Value) -> Value {
    let v = u.app.s.run(id, v);
    v.unwrap_or_else(|| panic!("{id}: {:?}", u.app.s.notice))
}
fn at(x: i64, y: i64) -> Value {
    json!({"x": x * 1_270_000, "y": y * 1_270_000})
}
fn channels() -> User {
    let mut u = User::new(Project::default());
    ok(&mut u, "project.new", json!({}));
    let q = json!({"name": "CH", "at": at(20, 20), "size": at(20, 16)});
    let sheet = ok(&mut u, "schematic.sheet_add", q)["id"].clone();
    for (part, name, value, x, y) in [
        ("OPAMP", "U1", "OPAMP", 40, 40),
        ("R", "R1", "10k", 24, 40),
        ("R", "R2", "100k", 40, 26),
    ] {
        let q = json!({"part": part, "designator": name, "value": value, "at": at(x, y), "sheet": sheet});
        ok(&mut u, "schematic.place", q);
    }
    for (name, pins) in [
        ("IN", vec!["R1.1"]),
        ("FB", vec!["R1.2", "U1.2", "R2.1"]),
        ("OUT", vec!["U1.6", "R2.2"]),
        ("GND", vec!["U1.3"]),
    ] {
        ok(&mut u, "schematic.net", json!({"name": name, "pins": pins}));
    }
    u.wait(0.3);
    u
}
#[test]
fn a_channel_is_drawn_once_and_shown_four_times() {
    let mut u = channels();
    let root = u.app.s.schematic.sheet;
    u.press(Key::F);
    u.wait(0.2);
    let mid = u.on(30, 30);
    u.click(mid);
    u.wait(0.1);
    let field = u.field("Channels");
    u.click(field);
    u.cmd(Key::A);
    u.type_text("4");
    u.press(Key::Enter);
    u.wait(0.2);
    assert_eq!(u.sheet().children[0].repeat, 4);
    u.see("CH (4 channels)");
    u.shot("box");
    // Inside, the names are those of the channel in the status bar.
    let mid = u.on(30, 30);
    u.double_click(mid);
    u.press(Key::F);
    u.wait(0.2);
    assert_eq!(u.sheet().name, "CH");
    u.see("U1_CH1\nOPAMP");
    u.shot("first");
    u.click_text("Channel CH1 of 4");
    u.wait(0.2);
    u.shot("menu");
    u.click_text("CH3");
    u.wait(0.2);
    u.see("U1_CH3\nOPAMP");
    u.see("Channel CH3 of 4");
    // An edit is one of the drawing, and says so.
    let r2 = u.pt(u.symbol("R2").at);
    u.click(r2);
    u.wait(0.1);
    u.shot("part");
    assert!(
        u.texts
            .iter()
            .any(|t| t.0.contains("changes in every channel"))
    );
    let field = u.field("Value");
    u.click(field);
    u.cmd(Key::A);
    u.type_text("47k");
    u.press(Key::Enter);
    assert_eq!(u.symbol("R2").fields["value"], "47k");
    // From a part on the board back to its channel.
    ok(&mut u, "board.update_from_schematic", json!({}));
    let p = u.app.s.session.project().clone();
    let b = p.board.as_ref().unwrap();
    let id = b.footprints.iter().find(|f| f.1.designator == "U1_CH4");
    u.app.s.board.selected = vec![Item::Footprint(*id.unwrap().0)];
    u.app.workspace = 1;
    u.wait(0.2);
    u.app.action("show.schematic");
    u.wait(0.2);
    u.see("U1_CH4\nOPAMP");
    assert!(matches!(u.app.s.schematic.selected[..], [Item::Symbol(..)]));
    // And out: the box is used once more.
    u.app.action("sheet.up");
    u.wait(0.2);
    assert_eq!(u.app.s.schematic.sheet, root);
    let mid = u.on(30, 30);
    u.click(mid);
    u.wait(0.1);
    u.go(mid);
    u.pinch(0.4);
    u.click_text("Use this sheet again");
    u.wait(0.1);
    u.shot("again");
    let (a, b) = (u.on(43, 20), u.on(56, 34));
    u.click(a);
    u.click(b);
    u.wait(0.1);
    let all = &u.sheet().children;
    assert_eq!(all.len(), 2, "{}", u.notice());
    let p = u.app.s.session.project();
    assert_eq!(p.sheets[&all[1].sheet].same_as, Some(all[0].sheet));
    assert_eq!(p.uses().len(), 6);
    let mid = u.on(50, 27);
    u.double_click(mid);
    u.wait(0.2);
    u.see("U1_CHB\nOPAMP");
    u.shot("second");
    // The parts table has every channel; a value goes to the drawing.
    u.app.action("tool.table");
    u.wait(0.2);
    u.see("R1_CH2");
    u.shot("table");
}
/// One channel gets a value of its own and then a sheet of its own, by hand; the palette finds the others.
#[test]
fn one_channel_is_changed_found_and_separated() {
    let mut u = channels();
    let q = json!({"sheet": "CH", "channels": 3});
    ok(&mut u, "schematic.sheet_set", q);
    // Search by the name a part has in its channel.
    u.cmd(Key::K);
    u.wait(0.1);
    u.type_text("R2_CH3");
    u.wait(0.1);
    u.see("R2_CH3");
    u.shot("search");
    u.press(Key::Enter);
    u.wait(0.3);
    assert_eq!(u.sheet().name, "CH");
    u.see("Channel CH3 of 3");
    assert!(matches!(u.app.s.schematic.selected[..], [Item::Symbol(..)]));
    u.click_text("Only CH3");
    u.wait(0.1);
    let field = u.field("Value");
    u.click(field);
    u.cmd(Key::A);
    u.type_text("22k");
    u.press(Key::Enter);
    u.wait(0.2);
    assert_eq!(u.symbol("R2").fields["value"], "100k", "{}", u.notice());
    assert_eq!(u.app.s.session.project().channels.len(), 1);
    u.see("R2_CH3\n22k");
    u.shot("own value");
    u.app.action("tool.table");
    u.wait(0.2);
    u.see("22k");
    u.shot("own value in the table");
    u.app.action("tool.select");
    u.app.action("sheet.up");
    u.press(Key::F);
    u.wait(0.2);
    let mid = u.on(30, 28);
    u.click(mid);
    u.wait(0.1);
    u.click_text("Give CH1 a sheet of its own");
    u.wait(0.3);
    assert_eq!(u.sheet().children.len(), 2, "{}", u.notice());
    u.see("CH (2 channels)");
    u.press(Key::F);
    u.wait(0.2);
    u.shot("separated");
    // Harnesses are defined with nothing selected.
    u.press(Key::Escape);
    u.wait(0.1);
    u.click_text("Harnesses");
    u.wait(0.3);
    let field = u.field("Harness");
    u.click(field);
    u.type_text("SPI");
    let field = u.field("Signals");
    u.click(field);
    u.type_text("SCK MOSI MISO CS");
    u.wait(0.1);
    u.click_text("Add harness");
    u.wait(0.1);
    let all = &u.app.s.session.project().harnesses;
    assert_eq!(all["SPI"], "SCK MOSI MISO CS");
    u.shot("harness");
}
