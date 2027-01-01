//! Whole sessions of work, done as a person does them.
use super::LIBRARY;
use super::drive::User;
use cc_model::*;
use egui::{Key, Modifiers, PointerButton, vec2};
use serde_json::json;

fn empty() -> User {
    let mut u = User::new(samples::divider());
    u.app.command("project.new");
    u.wait(0.2);
    u
}
/// With the installed libraries; `None` if there are none.
fn stocked() -> Option<User> {
    let mut u = empty();
    let ctx = u.ctx.clone();
    u.app.read_libraries(&ctx);
    for _ in 0..3000 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        u.frame(vec![]);
        if !u.app.s.libraries.busy() {
            break;
        }
    }
    cc_library::shared().filter(|x| !x.entries.is_empty())?;
    Some(u)
}
/// Lets the background search and the loading of the preview finish.
fn settle(u: &mut User) {
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        u.frame(vec![]);
    }
}

#[test]
#[ignore = "needs the installed libraries"]
fn a_regulator_board_from_nothing() {
    let Some(mut u) = stocked() else { return };
    u.shot("empty");
    u.click_text("Library");
    u.shot("library-ws");
    u.click_text("Schematic");
    u.click_text("Open the library");
    settle(&mut u);
    u.shot("library-dock");
    u.type_text("ams1117-3.3");
    settle(&mut u);
    u.shot("typed");
    u.press(Key::Enter);
    settle(&mut u);
    let c = u.canvas().center();
    u.go(c);
    u.shot("ghost");
    u.press(Key::R);
    u.shot("ghost-rotated");
    for _ in 0..3 {
        u.press(Key::R);
    }
    u.click(c);
    settle(&mut u);
    u.shot("placed");
    u.press(Key::Escape);
    u.shot("escaped");
    // capacitors from the toolbar, turned while placing
    let at = u.canvas().center();
    u.press(Key::P);
    u.type_text("c");
    settle(&mut u);
    u.shot("again");
    u.press(Key::Escape);
    u.shot("esc-in-search");
    u.press(Key::Escape);
    u.app.action("place:C");
    u.go(at + vec2(-150.0, 90.0));
    u.click(at + vec2(-150.0, 90.0));
    u.click(at + vec2(150.0, 90.0));
    u.shot("caps");
    u.cmd(Key::Z);
    u.shot("undo-while-placing");
    u.click(at + vec2(150.0, 90.0));
    // straight to another part
    for (what, x, y) in [("conn_01x02", -260.0, 0.0), ("lm358", 230.0, -120.0)] {
        u.press(Key::P);
        u.shot("p");
        u.type_text(what);
        settle(&mut u);
        u.shot(what);
        u.press(Key::Enter);
        settle(&mut u);
        u.click(at + vec2(x, y));
        settle(&mut u);
        u.press(Key::Escape);
        u.shot("one more");
    }
    let power = u.see("Tools") + vec2(114.0, 0.0);
    u.click(power);
    u.shot("power");
    u.click_text("GND");
    u.click(at + vec2(0.0, 170.0));
    u.press(Key::Escape);
    u.press(Key::W);
    u.shot("wire");
    // pin to pin; a little beside the pin
    for (a, b) in [
        (("J1", "1"), ("U1", "3")),
        (("C1", "1"), ("U1", "3")),
        (("U1", "2"), ("C2", "1")),
        (("U1", "1"), ("#PWR1", "1")),
        (("C1", "2"), ("#PWR1", "1")),
        (("C2", "2"), ("#PWR1", "1")),
        (("J1", "2"), ("C1", "2")),
    ] {
        let (from, to) = (u.pin(a.0, a.1), u.pin(b.0, b.1));
        u.click(from + vec2(3.0, -3.0));
        u.go(to + vec2(-3.0, 3.0));
        u.shot("wiring");
        u.click(to + vec2(-3.0, 3.0));
    }
    u.shot("wired");
    assert_eq!(u.sheet().wires.len(), 7);
    u.press(Key::Escape);
    // name the net at the input
    let at = (u.pin("J1", "1") + u.pin("U1", "3").to_vec2()) / 2.0;
    u.click(at);
    u.shot("net");
    let name = u.field("Name");
    u.click(name);
    u.type_text("VIN");
    u.press(Key::Enter);
    u.shot("named");
    // findings
    let texts: Vec<_> = u.texts.iter().map(|t| t.0.clone()).collect();
    let erc = texts
        .iter()
        .find(|t| t.contains("error") || t.contains("warning"))
        .cloned();
    if let Some(t) = erc {
        u.click_text(&t);
        u.shot("findings");
        let first = u
            .texts
            .iter()
            .find(|t| t.1.left() < 200.0 && t.0.contains("input"))
            .map(|t| t.1.center());
        if let Some(q) = first {
            u.click(q);
            u.shot("finding");
        }
    }
    // properties of C1
    let c1 = u.pt(u.symbol("C1").at);
    u.click(c1);
    let v = u.field("Value");
    u.click(v);
    u.shot("value-focus");
    u.cmd(Key::A);
    u.type_text("10u");
    u.press(Key::Tab);
    u.shot("value-tab");
    // change and click another part right away
    let v = u.field("Value");
    u.click(v);
    u.cmd(Key::A);
    u.type_text("22u");
    let c2 = u.pt(u.symbol("C2").at);
    u.click(c2);
    u.shot("value-by-click");
    let value = |y: &str| u.symbol(y).fields["value"].clone();
    assert_eq!((value("C1"), value("C2")), ("22u".into(), "100n".into()));
    u.click_text("0805");
    settle(&mut u);
    u.shot("chooser");
    u.type_text("1206");
    settle(&mut u);
    u.shot("chooser-typed");
    u.press(Key::Enter);
    settle(&mut u);
    u.shot("chosen");
    let footprint = u.symbol("C2").fields["footprint"].clone();
    assert_eq!(footprint, "Capacitor_SMD:C_1206_3216Metric");
    // annotate
    u.click_text("Tools");
    let t = u.see("Tools") + vec2(50.0, 0.0);
    u.click(t);
    u.shot("annotate");
    if u.find("Annotate").is_some() {
        u.click_text("Cancel");
    }
    // title block
    u.press(Key::Escape);
    u.press(Key::Escape);
    let t = u.field("Title");
    u.click(t);
    u.type_text("Regulator");
    u.press(Key::Tab);
    u.type_text("Me");
    u.click_text("No frame");
    u.shot("paper-menu");
    u.click_text("A4");
    u.wait(0.2);
    u.shot("a4");
    // save and reopen
    let dir = std::env::temp_dir().join(format!("cc-session-{}", std::process::id()));
    u.app.s.path = Some(dir.join("Regulator"));
    std::fs::create_dir_all(&dir).unwrap();
    u.cmd(Key::S);
    u.shot("saved");
    let before = u.app.s.session.project().clone();
    u.app.command("app.home");
    u.wait(0.2);
    u.shot("home");
    u.click_text("New project");
    u.wait(0.2);
    u.shot("new");
    u.app.command("app.home");
    u.wait(0.2);
    u.click_text("Regulator");
    u.wait(0.2);
    u.shot("reopened");
    assert_eq!(before.sheets, u.app.s.session.project().sheets);
    std::fs::remove_dir_all(dir).unwrap();
}

const LEFT: PointerButton = PointerButton::Primary;

#[test]
fn a_part_from_the_list_is_turned_and_placed_without_leaving_the_keyboard() {
    let mut u = empty();
    // The left dock is hidden: the button must still show the library.
    u.cmd(Key::Num1);
    u.click_text("Open the library");
    u.type_text("operational");
    settle(&mut u);
    u.press(Key::Enter);
    let at = u.canvas().center();
    u.go(at);
    u.press(Key::R);
    u.click(at);
    assert_eq!(
        u.symbol("U1").rot,
        Angle(90_000),
        "R turned the part, not the search"
    );
    u.press(Key::Escape);
    assert_eq!(u.app.s.schematic.tool, "select");
    // P again: typing replaces the old search.
    u.press(Key::P);
    u.type_text("inductor");
    settle(&mut u);
    u.press(Key::Enter);
    let at = at + vec2(150.0, 0.0);
    u.click(at);
    u.press(Key::Escape);
    assert_eq!(u.sheet().symbols.len(), 2);
    u.symbol("L1");
    u.shot("placed");
}
#[test]
fn escape_and_undo_take_back_the_latest_thing_only() {
    let mut u = User::new(samples::divider());
    let home = u.symbol("R2").at;
    let at = u.pt(home);
    u.drag(at, at + vec2(0.0, 60.0));
    let moved = u.symbol("R2").at;
    assert_ne!(moved, home);
    // Esc and undo during a drag end the drag; the change before it stays.
    for key in [Key::Escape, Key::Z] {
        let at = u.pt(moved);
        u.wait(0.4);
        u.go(at);
        u.button(LEFT, true);
        u.go(at + vec2(-80.0, 40.0));
        let m = if key == Key::Z {
            Modifiers::COMMAND
        } else {
            Modifiers::NONE
        };
        u.key(m, key);
        u.go(at + vec2(-90.0, 50.0));
        u.button(LEFT, false);
        u.wait(0.1);
        assert_eq!(u.symbol("R2").at, moved, "{key:?}");
        assert_eq!(
            u.app.s.schematic.selected.len(),
            1,
            "{key:?} keeps the selection"
        );
    }
    // A menu: Esc closes it and nothing else.
    let at = u.pt(moved);
    u.right_click(at);
    u.see("Duplicate");
    u.press(Key::Escape);
    u.wait(0.2);
    assert_eq!(u.find("Duplicate"), None);
    assert_eq!(u.app.s.schematic.selected.len(), 1);
    // A paste: undo puts the clipboard down.
    u.cmd(Key::C);
    u.cmd(Key::V);
    assert_eq!(u.app.s.schematic.tool, "paste");
    u.cmd(Key::Z);
    assert_eq!(u.app.s.schematic.tool, "select");
    assert_eq!(u.symbol("R2").at, moved);
    // A wire: Backspace takes the last point back and deletes nothing.
    u.press(Key::W);
    let (a, b) = (u.on(4, 8), u.on(8, 8));
    u.click(a);
    u.click(b);
    u.press(Key::Backspace);
    assert_eq!(u.app.s.schematic.draft.len(), 1);
    u.symbol("R2");
    u.press(Key::Escape);
    u.press(Key::Escape);
    u.cmd(Key::Z);
    assert_eq!(u.symbol("R2").at, home);
}
#[test]
fn a_wire_does_not_run_over_a_foreign_pin() {
    let mut u = empty();
    let g = 1_270_000;
    for (part, x, y) in [("R", 0, 0), ("C", 8, 10)] {
        let at = Pt::new(x * g, y * g);
        u.app
            .s
            .run("schematic.place", json!({"part": part, "at": at}))
            .unwrap();
    }
    u.app.s.schematic.fitted = false;
    u.wait(0.2);
    u.press(Key::W);
    // Across and then down would touch C1.1 on the way to C1.2.
    let (from, to) = (u.pin("R1", "2"), u.pin("C1", "2"));
    u.click(from);
    // A little beside the pin still hits it.
    u.click(to + vec2(4.0, 3.0));
    u.shot("wire");
    let (nets, _) = cc_net::extract(u.app.s.session.project());
    let net = nets.iter().find(|n| !n.wires.is_empty()).unwrap();
    let pins: Vec<_> = net.pins.iter().map(|p| p.1.pin.as_str()).collect();
    assert_eq!(pins, ["2", "2"]);
    // Space bends the preview the other way.
    u.cmd(Key::Z);
    u.click(from);
    u.press(Key::Space);
    u.click(to);
    let (nets, _) = cc_net::extract(u.app.s.session.project());
    assert_eq!(nets.iter().map(|n| n.pins.len()).max(), Some(3));
}
#[test]
fn typed_values_are_never_lost() {
    let mut u = User::new(samples::divider());
    let at = u.pt(u.symbol("R1").at);
    u.click(at);
    let value = |u: &User, y: &str| u.symbol(y).fields["value"].clone();
    // The first click selects the old value; the click on another part commits the new one.
    let field = u.field("Value");
    u.click(field);
    u.type_text("470");
    let at = u.pt(u.symbol("R2").at);
    u.click(at);
    assert_eq!(
        (value(&u, "R1"), value(&u, "R2")),
        ("470".into(), "1k".into())
    );
    // Saving in the middle of typing saves what is typed.
    let dir = std::env::temp_dir().join(format!("cc-session-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    u.app.s.path = Some(dir.join("p"));
    let field = u.field("Value");
    u.click(field);
    u.type_text("2k2");
    u.cmd(Key::S);
    u.wait(0.1);
    assert_eq!(value(&u, "R2"), "2k2");
    assert!(!u.app.s.dirty(), "{}", u.notice());
    std::fs::remove_dir_all(&dir).unwrap();
}
/// Clicking somewhere else ends typing, also when that takes the field away.
#[test]
fn a_typed_value_survives_a_change_of_the_workspace() {
    for way in ["PCB", "home", "theme", "Autoroute"] {
        let mut u = User::new(samples::divider());
        let at = u.pt(u.symbol("R1").at);
        u.click(at);
        let field = u.field("Value");
        u.click(field);
        u.type_text("470");
        match way {
            "home" => u.click(egui::pos2(22.0, 20.0)),
            // A key of the program works while typing.
            "theme" => u.cmd(Key::Comma),
            "Autoroute" => u.click_text("Update PCB"),
            text => u.click_text(text),
        }
        u.wait(0.2);
        assert_eq!(u.symbol("R1").fields["value"], "470", "{way}");
        let there = match way {
            "PCB" => u.app.workspace == 1,
            "home" => matches!(u.app.window, Some(super::Window::Start(_))),
            "theme" => matches!(u.app.window, Some(super::Window::Preferences(_))),
            _ => !u.notice().is_empty(),
        };
        assert!(there, "{way}: {:?}", u.app.window);
    }
}
#[test]
fn a_wheel_zooms_and_a_trackpad_moves_the_sheet() {
    let mut u = User::new(samples::divider());
    let at = u.on(4, 0);
    u.go(at);
    let before = u.app.s.schematic.view;
    u.scroll(vec2(0.0, 1.0), true);
    let zoomed = u.app.s.schematic.view;
    assert!(zoomed.scale > before.scale);
    assert!(
        u.on(4, 0).distance(at) < 1.0,
        "the point under the pointer stays"
    );
    u.scroll(vec2(-30.0, -60.0), false);
    let v = u.app.s.schematic.view;
    assert_eq!(v.scale, zoomed.scale);
    assert!(u.on(4, 0).distance(at + vec2(-30.0, -60.0)) < 1.0);
    u.pinch(1.5);
    assert!(u.app.s.schematic.view.scale > 1.4 * v.scale);
    let from = u.canvas().center();
    for button in [PointerButton::Middle, PointerButton::Secondary] {
        let was = u.on(0, 0);
        u.drag_with(from, from + vec2(40.0, 20.0), button);
        assert!(u.on(0, 0).distance(was + vec2(40.0, 20.0)) < 1.0);
        assert_eq!(u.find("Select all"), None, "a drag opens no menu");
    }
    // Shift and the wheel go sideways.
    let was = u.on(0, 0);
    u.hold(Modifiers::SHIFT);
    u.scroll(vec2(0.0, 1.0), true);
    u.hold(Modifiers::NONE);
    let now = u.on(0, 0);
    assert!(now.x > was.x + 5.0 && (now.y - was.y).abs() < 1.0);
}
#[test]
fn sheets_ports_texts_and_paper() {
    let mut u = User::new(samples::divider());
    let c = u.canvas().center();
    u.go(c);
    u.scroll(vec2(0.0, -4.0), true);
    u.app.action("tool.sheet");
    u.wait(0.1);
    u.type_text("Supply");
    let (a, b) = (u.on(6, 6), u.on(14, 12));
    u.click(a);
    u.click(b);
    assert_eq!(u.sheet().children.len(), 1);
    // Two ports, each typed without clicking the field.
    u.app.action("tool.port");
    u.wait(0.1);
    for (name, y) in [("EN", 8), ("PG", 10)] {
        u.type_text(name);
        let edge = u.on(6, y);
        u.click(edge);
    }
    let names: Vec<_> = u.sheet().children[0]
        .ports
        .iter()
        .map(|p| p.0.clone())
        .collect();
    assert_eq!(names, ["EN", "PG"]);
    u.press(Key::Escape);
    u.press(Key::Escape);
    // The suggested text is replaced, not typed into.
    u.app.action("tool.text");
    u.wait(0.1);
    u.type_text("Input");
    let at = u.on(0, 8);
    u.click(at);
    let text = u.sheet().shapes.values().next().unwrap();
    assert!(matches!(&text.kind, DrawingKind::Text { text, .. } if text == "Input"));
    // In and out again.
    let mid = u.on(10, 9);
    u.double_click(mid);
    assert_eq!(u.sheet().name, "Supply");
    u.app.action("sheet.up");
    u.wait(0.1);
    assert_eq!(u.sheet().children.len(), 1);
    // A new paper is in view as a whole.
    u.press(Key::Escape);
    u.press(Key::Escape);
    u.click_text("No frame");
    u.click_text("A4");
    u.wait(0.2);
    u.shot("paper");
    let far = u.pt(cc_model::paper_size("A4").unwrap());
    assert!(u.canvas().contains(u.on(0, 0)) && u.canvas().contains(far));
}
#[test]
fn find_in_a_crowded_sheet() {
    let mut u = User::new(samples::divider());
    let g = 1_270_000;
    let place = |i: i64| {
        let at = Pt::new((20 + 8 * (i % 20)) * g, 10 * (i / 20) * g);
        (
            "schematic.place".to_string(),
            json!({"part": "R", "at": at}),
        )
    };
    let cmds: Vec<_> = (0..300).map(place).collect();
    u.app.s.batch(&cmds).unwrap();
    u.app.s.schematic.fitted = false;
    u.wait(0.1);
    u.shot("many");
    u.cmd(Key::K);
    u.type_text("r170");
    u.press(Key::Enter);
    u.wait(0.1);
    // Selected, in the middle and large enough to read.
    assert_eq!(u.app.s.schematic.selected.len(), 1);
    let at = u.pt(u.symbol("R170").at);
    assert!(at.distance(u.canvas().center()) < 1.0);
    u.see("R170\n1k");
    u.cmd(Key::F);
    u.type_text("R29");
    u.shot("filter");
    u.see("Components (11)");
    // Everything moves together, marks by hand included.
    let dots = u.sheet().junctions.clone();
    u.press(Key::Escape);
    u.press(Key::F);
    u.cmd(Key::A);
    let at = u.pt(u.symbol("R50").at);
    u.drag(at, at + vec2(0.0, 30.0));
    assert_ne!(u.sheet().junctions, dots);
    u.cmd(Key::K);
    u.type_text("replace");
    u.press(Key::Enter);
    u.wait(0.1);
    u.see("Replace with");
}
#[test]
fn a_part_from_scratch() {
    let mut u = User::new(samples::divider());
    u.size.y += 160.0;
    u.app.workspace = LIBRARY;
    u.wait(0.1);
    u.app.action("part.new");
    u.wait(0.1);
    u.shot("new");
    u.click_text("Open the footprint wizard");
    u.click_text("Chip (R, C, L)");
    u.click_text("SOIC, SSOP, TSSOP");
    u.click_text("Use this footprint");
    u.shot("built");
    let name = u.texts.iter().find(|t| t.0 == "Name").unwrap().1.center();
    u.click(name + vec2(110.0, 0.0));
    u.type_text("TPS1");
    // One click saves the part and hangs it at the pointer.
    u.press(Key::Enter);
    u.app.action("part.place");
    u.wait(0.1);
    assert_eq!(
        (u.app.workspace, u.app.s.schematic.tool.as_str()),
        (0, "place")
    );
    let at = u.canvas().center();
    u.click(at);
    u.press(Key::Escape);
    let part = u.symbol("U1").part;
    let pins = |u: &User| u.app.s.session.project().parts[&part].pins.len();
    assert_eq!(pins(&u), 8);
    // The schematic follows a change.
    u.app.workspace = LIBRARY;
    u.wait(0.1);
    u.app.action("part.pin");
    u.wait(0.1);
    u.cmd(Key::S);
    u.wait(0.1);
    u.app.workspace = 0;
    u.wait(0.1);
    u.shot("arrived");
    assert_eq!(pins(&u), 9);
}
/// The test runs itself again with a library folder of its own.
#[test]
fn parts_go_between_the_project_and_own_libraries() {
    const DIR: &str = "CIRCUITCRAFT_LIBRARIES";
    const RUN: &str = "CC_TEST_LIBRARIES";
    if std::env::var_os(RUN).is_none() {
        let name = "shell::sessions::parts_go_between_the_project_and_own_libraries";
        let dir = std::env::temp_dir().join(format!("cc-own-{}", std::process::id()));
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact"])
            .envs([(DIR, dir.as_os_str()), (RUN, "1".as_ref())])
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(dir);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{text}");
        return;
    }
    let mut u = User::new(samples::divider());
    u.app.workspace = LIBRARY;
    u.wait(0.1);
    u.app.action("part.libraries");
    u.wait(0.1);
    u.shot("none");
    // The first library, then a second one.
    let field = u.field("Name");
    u.click(field);
    u.type_text("Mine");
    u.click_text("Create library");
    u.wait(0.2);
    let field = u.texts.iter().rfind(|t| t.0 == "Name").unwrap().1.center();
    u.click(field + vec2(110.0, 0.0));
    u.type_text("Old");
    u.click_text("New library");
    u.wait(0.2);
    assert_eq!(u.notice(), "Created: Old");
    // A part of the project is dragged into the library on view.
    let row = |u: &User, name: &str, right: bool| {
        let (left, edge) = (cc_ui::dock::LEFT, 1280.0 - cc_ui::dock::RIGHT);
        let dock = if right { edge..1280.0 } else { 0.0..left };
        let all = u.texts.iter().filter(|t| t.0 == name);
        let mut all = all.map(|t| t.1.center());
        all.rfind(|p| dock.contains(&p.x))
    };
    let part = u
        .app
        .s
        .session
        .project()
        .parts
        .values()
        .next()
        .unwrap()
        .name
        .clone();
    let (from, to) = (
        row(&u, &part, false).unwrap(),
        u.see("Library") + vec2(0.0, 40.0),
    );
    u.go(from);
    u.button(LEFT, true);
    u.go(to);
    u.shot("dragging");
    u.button(LEFT, false);
    u.wait(0.2);
    assert_eq!(u.notice(), format!("Saved to Old:{part}"));
    // Again: it is there already, and one click replaces it.
    u.drag(from, to);
    u.wait(0.2);
    u.shot("exists");
    u.click_text("Replace");
    u.wait(0.2);
    assert_eq!(u.notice(), format!("Saved to Old:{part}"));
    let mine = row(&u, &part, true).unwrap();
    u.right_click(mine);
    u.shot("menu");
    u.press(Key::Escape);
    u.wait(0.2);
    u.click_text("Remove");
    u.wait(0.2);
    u.shot("removed");
    assert_eq!(row(&u, &part, true), None);
    u.click_text("Put back");
    u.wait(0.2);
    u.shot("back");
    assert!(row(&u, &part, true).is_some(), "{}", u.notice());
    // Another library was chosen: it stays chosen whatever is done in it, although the part on screen is from "Old".
    assert_eq!(u.symbol_library(&part), format!("Old:{part}"));
    let mine = u.app.s.library.choose_library("Mine");
    assert!(mine);
    u.wait(0.2);
    let other = "1N4148";
    let (from, to) = (
        row(&u, other, false).unwrap(),
        u.see("Library") + vec2(0.0, 40.0),
    );
    u.drag(from, to);
    u.wait(0.2);
    assert_eq!(u.notice(), format!("Saved to Mine:{other}"));
    let from = row(&u, other, true).unwrap();
    u.click(from);
    u.click_text("Remove");
    u.wait(0.2);
    assert_eq!(u.notice(), format!("Removed: Mine:{other}"));
    u.see("Parts in Mine");
    assert!(u.app.s.library.choose_library("Old"));
    u.wait(0.2);
    // One "Close", not one that works and one that does not.
    assert_eq!(
        u.texts.iter().filter(|t| t.0.starts_with("Close")).count(),
        1
    );
    let field = u.texts.iter().rfind(|t| t.0 == "Name").unwrap().1.center();
    u.click(field + vec2(110.0, 0.0));
    u.type_text("New");
    u.click_text("Rename Old");
    u.wait(0.2);
    assert_eq!(u.notice(), "Renamed to: New");
    let parts = &u.app.s.session.project().parts;
    assert!(
        parts
            .values()
            .any(|p| p.fields.get("library") == Some(&format!("New:{part}")))
    );
    u.app.s.prefs.light = true;
    u.wait(0.2);
    u.shot("light");
}
#[test]
fn the_sheet_shows_the_active_variant_and_leads_to_the_board() {
    let mut u = User::new(samples::divider());
    let r1 = |u: &User| {
        let all = &u.sheet().symbols;
        *all.iter().find(|x| x.1.designator == "R1").unwrap().0
    };
    let id = r1(&u);
    let v = u.app.s.run("variant.set", json!({"name": "Lite"})).unwrap();
    let assign =
        json!({"id": v["id"], "symbols": [id], "fields": {"value": "0R"}, "fitted": false});
    u.app.s.run("variant.assign", assign).unwrap();
    u.app
        .s
        .run("variant.activate", json!({"id": v["id"]}))
        .unwrap();
    u.wait(0.1);
    u.see("R1\n0R");
    u.see("Variant Lite");
    // A bus is drawn wider than a wire.
    let sheet = u.app.s.schematic.sheet;
    let wire = *u.sheet().wires.keys().next().unwrap();
    let name = json!({"sheet": sheet, "wire": wire, "name": "D[0..7]"});
    u.app.s.run("net.rename", name).unwrap();
    u.wait(0.1);
    let at = u.pt(u.symbol("R1").at);
    u.right_click(at);
    u.shot("variant");
    assert_eq!(
        u.symbol("R1").fields["value"],
        "330",
        "the base design stays"
    );
    u.click_text("Show on board");
    u.wait(0.1);
    u.shot("board");
    assert_eq!(u.app.workspace, 1);
    assert!(matches!(u.app.s.board.selected[..], [Item::Footprint(_)]));
}
#[test]
#[ignore = "only pictures: start page, search, preferences, both themes, two sizes, hidden docks"]
fn windows() {
    let mut u = User::new(samples::divider());
    for size in [vec2(1280.0, 720.0), vec2(1920.0, 1080.0)] {
        u.size = size;
        u.wait(0.3);
        u.app.command("app.home");
        u.wait(0.3);
        u.shot("start");
        u.press(Key::Escape);
        u.cmd(Key::K);
        u.type_text("res");
        u.shot("palette");
        u.press(Key::ArrowDown);
        u.press(Key::Escape);
        u.cmd(Key::Comma);
        u.wait(0.2);
        u.shot("prefs");
        for page in ["Shortcuts", "Libraries"] {
            if u.find(page).is_some() {
                u.click_text(page);
                u.shot(page);
            }
        }
        u.press(Key::Escape);
        u.app.command("app.theme");
        u.wait(0.3);
        u.shot("theme");
        u.cmd(Key::Num1);
        u.cmd(Key::Num2);
        u.wait(0.3);
        u.shot("no-docks");
        u.cmd(Key::Num1);
        u.cmd(Key::Num2);
    }
}
/// Two buffers and their supply, as the library editor makes them.
fn dual(u: &mut User) -> String {
    let opamp = samples::parts()
        .into_iter()
        .find(|x| x.name == "OPAMP")
        .unwrap();
    let mut part = Part {
        name: "DUAL".into(),
        ..opamp
    };
    let own = std::mem::take(&mut part.drawings);
    let amp = PartUnit {
        drawings: own,
        ..Default::default()
    };
    let pins = std::mem::take(&mut part.pins);
    for (unit, first) in [(1, 0), (2, 10)] {
        for (i, x) in pins.iter().enumerate() {
            let number = (first + i + 1).to_string();
            part.pins.push(Pin {
                unit,
                number,
                ..x.clone()
            });
        }
    }
    let supply = pins.iter().take(2).enumerate().map(|(i, x)| Pin {
        unit: 3,
        number: (21 + i).to_string(),
        name: ["V+", "V-"][i].into(),
        kind: PinKind::PowerIn,
        ..x.clone()
    });
    part.pins.extend(supply);
    part.units = vec![amp.clone(), amp.clone(), amp];
    (part.spice, part.footprint) = (None, None);
    part.arrange_units();
    let v = u
        .app
        .s
        .run("library.part_save", json!({"part": part}))
        .unwrap();
    u.wait(0.1);
    v["id"].as_str().unwrap().into()
}
fn labels(u: &User) -> Vec<String> {
    let mut v: Vec<_> = u.sheet().symbols.values().map(Symbol::label).collect();
    v.sort();
    v
}
#[test]
fn units_are_placed_one_after_the_other() {
    let mut u = empty();
    let id = dual(&mut u);
    u.app.action(&format!("place:{id}"));
    u.wait(0.1);
    u.go(u.on(-10, -10));
    u.shot("first");
    u.see("Click to place unit A of DUAL, R turns, Esc ends");
    u.click(u.on(-10, -10));
    u.see("Click to place unit B of U1, R turns, Esc ends");
    u.click(u.on(-10, 5));
    u.see("Click to place unit C (power) of U1, R turns, Esc ends");
    u.shot("power-next");
    u.click(u.on(10, 5));
    // The component is whole: the next click starts another one.
    u.see("Click to place unit A of DUAL, R turns, Esc ends");
    u.click(u.on(10, -10));
    assert_eq!(labels(&u), ["U1A", "U1B", "U1C", "U2A"]);
    // Taking one back offers it again.
    u.cmd(Key::Z);
    u.see("Click to place unit A of DUAL, R turns, Esc ends");
    u.press(Key::Escape);
    u.cmd(Key::Z);
    assert_eq!(labels(&u), ["U1A", "U1B"]);
    u.click(u.on(-10, 5));
    u.shot("selected");
    u.see("U1B");
    u.click_text("Place the other units");
    u.click(u.on(10, 5));
    assert_eq!(labels(&u), ["U1A", "U1B", "U1C"]);
    assert_eq!(u.app.s.schematic.tool, "select", "nothing is left to place");
    // A free unit takes the place of the one on screen.
    u.cmd(Key::Z);
    u.click(u.on(-10, 5));
    let at = u.field("Unit");
    u.click(at);
    u.shot("choices");
    u.click_text("C (power)");
    u.wait(0.1);
    assert_eq!(labels(&u), ["U1A", "U1C"]);
}
#[test]
fn a_part_is_split_into_units() {
    let mut u = User::new(samples::divider());
    let id = dual(&mut u);
    u.app.workspace = LIBRARY;
    u.wait(0.1);
    u.click_text("DUAL");
    u.wait(0.1);
    u.shot("unit-a");
    u.see("Symbol  unit A");
    let part = |u: &User| {
        let id = PartId::try_from(id.clone()).unwrap();
        u.app.s.session.project().parts[&id].clone()
    };
    let old = part(&u);
    assert!(
        !crate::library::draft_dirty(&u.app.s),
        "looking changes nothing"
    );
    let at = u.field("Show unit");
    u.click(at);
    u.click_text("B");
    u.wait(0.1);
    u.see("Symbol  unit B");
    u.app.action("part.pin");
    u.wait(0.1);
    u.shot("pin-in-b");
    u.cmd(Key::S);
    u.wait(0.1);
    let new = part(&u);
    assert_eq!(
        (new.pins.len(), new.pins.last().unwrap().unit),
        (old.pins.len() + 1, 2)
    );
    assert_eq!(new.units[0].drawings, old.units[0].drawings);
    assert_eq!((&new.drawings, new.units.len()), (&old.drawings, 3));
    u.press(Key::Escape);
    u.wait(0.1);
    u.click_text("Remove unit");
    u.click_text("Remove unit");
    u.wait(0.1);
    u.see("Symbol");
    u.shot("one-piece");
    u.cmd(Key::S);
    u.wait(0.1);
    let left = part(&u);
    assert!(left.units.is_empty() && left.pins.iter().all(|p| p.unit == 0));
    assert!(!left.drawings.is_empty() && !left.pins.is_empty());
    u.click_text("Split into units");
    u.wait(0.1);
    u.see("Symbol  unit B");
    u.shot("split");
}
#[test]
#[ignore = "needs the installed libraries"]
fn units_of_installed_parts() {
    let Some(mut u) = stocked() else { return };
    u.app.action("tool.part");
    for (n, (query, count)) in [("74hc00", 5), ("lm358", 3)].into_iter().enumerate() {
        u.wait(0.1);
        if n > 0 {
            u.press(Key::P);
        }
        settle(&mut u);
        u.type_text(query);
        settle(&mut u);
        settle(&mut u);
        u.shot(query);
        u.press(Key::Enter);
        settle(&mut u);
        for i in 0..count {
            let at = u.on(-26 + 14 * i, 25 * n as i64 - 14);
            u.click(at);
            settle(&mut u);
        }
        u.press(Key::Escape);
        u.press(Key::Escape);
    }
    u.press(Key::F);
    u.shot("placed");
    let want = ["U1A", "U1B", "U1C", "U1D", "U1E", "U2A", "U2B", "U2C"];
    assert_eq!(labels(&u), want);
    // Wired by hand: the output of the first amplifier back to its input.
    u.press(Key::W);
    u.click(u.pin("U2", "1"));
    u.click(u.pin("U2", "2"));
    u.press(Key::Escape);
    u.app.command("board.update_from_schematic");
    u.wait(0.2);
    let b = u.app.s.session.project().board.clone().unwrap();
    assert_eq!(b.footprints.len(), 0, "neither has a footprint of its own");
    u.shot("wired");
}

#[test]
fn a_window_over_an_open_menu_still_closes() {
    let mut u = User::new(samples::divider());
    let r1 = u.pt(u.symbol("R1").at);
    u.right_click(r1);
    assert!(egui::Popup::is_any_open(&u.ctx));
    u.cmd(Key::Comma);
    assert!(u.app.window.is_some());
    u.press(Key::Escape);
    assert!(u.app.window.is_none(), "{:?}", u.app.window);
}
#[test]
fn the_right_dock_makes_room_for_the_assistant() {
    let mut u = User::new(samples::divider());
    assert!(u.find("Project").is_some());
    let wide = u.canvas().width();
    u.app.command("app.assistant");
    u.wait(0.3);
    assert!(u.canvas().width() > wide - 100.0, "{:?}", u.canvas());
    // A tool that asks for a name gets its dock, and only as long as it is active.
    u.app.action("tool.text");
    u.wait(0.3);
    u.see("New text");
    u.press(Key::Escape);
    u.wait(0.3);
    assert!(u.canvas().width() > 600.0);
    // The user has the last word.
    u.cmd(Key::Num2);
    u.wait(0.3);
    assert!(u.canvas().width() < 450.0);
    u.cmd(Key::Num2);
    u.wait(0.3);
    assert!(u.canvas().width() > 600.0 && !u.app.s.prefs.right_dock);
}
