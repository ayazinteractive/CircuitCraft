//! Every screen as a picture, and the rules of the look that can be checked without eyes.
//! `CC_SESSION=<folder> cargo test -p cc-app shell::look -- --ignored`
use super::drive::User;
use super::*;
use cc_model::{Item, NetName};
use egui::{Key, Modifiers, Vec2, vec2};

/// Lets the background work of a workspace finish.
fn settle(u: &mut User) {
    for i in 0..400 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        u.frame(vec![]);
        if i > 30 && u.app.s.work.is_none() {
            break;
        }
    }
    u.wait(0.3);
}
fn go(u: &mut User, workspace: usize) {
    (u.app.workspace, u.app.tab) = (workspace, 0);
    settle(u);
}
fn user(size: Vec2, light: bool) -> User {
    let mut u = User::new(cc_model::samples::divider());
    u.size = size;
    u.app.s.prefs.light = light;
    u.wait(0.3);
    u
}
fn schematic(u: &mut User) {
    u.shot("schematic");
    let at = u.pt(u.symbol("R1").at);
    u.click(at);
    u.shot("symbol");
    u.right_click(at);
    u.shot("symbol-menu");
    u.press(Key::Escape);
    let at = (u.pin("R1", "2") + u.pin("R2", "1").to_vec2()) / 2.0;
    u.click(at);
    u.shot("wire-selected");
    u.cmd(Key::A);
    u.shot("many-selected");
    u.press(Key::Escape);
    for tool in ["annotate", "replace", "table", "sheet", "port", "text"] {
        u.app.action(&format!("tool.{tool}"));
        u.wait(0.3);
        let c = u.size.to_pos2() / 2.0;
        u.go(c);
        u.shot(tool);
        u.press(Key::Escape);
        u.press(Key::Escape);
    }
    u.app.action("tool.select");
    u.app.action("menu.power");
    u.wait(0.2);
    u.shot("power-menu");
    u.press(Key::Escape);
    u.wait(0.3);
    u.app.action("erc.run");
    u.wait(0.2);
    u.shot("findings");
    u.app.action("erc.run");
    u.app.action("board.update_from_schematic");
    u.wait(0.2);
    u.shot("toast");
    u.wait(6.0);
    u.app.command("app.search");
    u.wait(0.2);
    u.shot("search-empty");
    u.type_text("grid");
    u.shot("search");
    u.press(Key::Escape);
}
fn board(u: &mut User) {
    u.app.s = crate::pcb::tests::pictures::routed();
    u.app.s.prefs.light = !Tokens::get(&u.ctx).dark;
    u.app.s.chat.agents = Some(Vec::new());
    go(u, 1);
    for (tab, name) in ["layout", "route", "check", "output"]
        .into_iter()
        .enumerate()
    {
        u.app.tab = tab;
        u.wait(0.2);
        u.shot(name);
    }
    u.app.tab = 0;
    for name in ["Parts", "Nets", "Checks", "Layers"] {
        // The first one is the tab.
        let at = u.texts.iter().find(|t| t.0 == name).unwrap().1.center();
        u.click(at);
        settle(u);
        u.shot(&format!("left-{name}"));
    }
    let b = u.app.s.session.project().board.clone().unwrap();
    let part = Item::Footprint(*b.footprints.keys().next().unwrap());
    let track = Item::Track(*b.tracks.keys().next().unwrap());
    let zone = Item::Zone(*b.zones.keys().next().unwrap());
    for (name, items) in [
        ("part", vec![part.clone()]),
        ("track", vec![track.clone()]),
        ("zone", vec![zone]),
        ("several", vec![part, track]),
    ] {
        u.app.s.board.selected = items;
        u.wait(0.2);
        u.shot(name);
    }
    u.app.s.board.selected.clear();
    u.app.command("panel.set");
    u.wait(0.3);
    u.shot("panel-none");
    u.click_text("Make a panel");
    u.wait(0.3);
    u.shot("panel-score");
    u.click_text("Tabs");
    u.wait(0.3);
    u.shot("panel-tabs");
    u.press(Key::Escape);
    for tool in ["route.track", "tool.zone", "tool.text", "tool.place"] {
        u.app.action(tool);
        let c = u.size.to_pos2() / 2.0;
        u.go(c);
        u.shot(tool);
        u.press(Key::Escape);
        u.press(Key::Escape);
    }
    // A track on its way over foreign copper.
    u.app.action("route.track");
    let id = *b
        .footprints
        .iter()
        .find(|f| f.1.designator == "R1")
        .unwrap()
        .0;
    let f = &b.footprints[&id];
    u.app.s.board.draft = vec![cc_geom::place(f.footprint.pads[0].at, f.at, f.rot, f.back)];
    let c = u.size.to_pos2() / 2.0;
    u.go(c + vec2(-60.0, 90.0));
    settle(u);
    u.shot("routing");
    u.press(Key::Escape);
    u.press(Key::Escape);
    // A tooltip.
    let at = u.see("Output") + vec2(269.0, 0.0);
    u.go(at);
    u.wait(1.5);
    u.shot("tooltip");
    let net = NetName("0".into());
    u.app.s.board.selected = vec![Item::Net(net)];
    u.wait(0.2);
    u.shot("net");
    u.app.s.board.selected.clear();
    u.app.action("route.auto");
    u.frame(vec![]);
    u.frame(vec![]);
    u.shot("busy");
    settle(u);
    for w in ["rules", "stackup", "output"] {
        u.app.action(&format!("window.{w}"));
        u.wait(0.3);
        u.shot(w);
        u.press(Key::Escape);
        u.wait(0.3);
    }
    go(u, 3);
    settle(u);
    u.shot("3d");
}
fn simulate(u: &mut User) {
    go(u, 2);
    u.shot("simulate");
    for kind in ["Operating point", "Transient", "AC sweep", "DC sweep"] {
        if let Some(now) = ["Operating point", "Transient", "AC sweep", "DC sweep"]
            .into_iter()
            .find_map(|k| u.find(k))
        {
            u.click(now);
            u.wait(0.2);
            u.click_text(kind);
        }
        u.app.action("sim.run");
        settle(u);
        u.shot(kind);
    }
}
fn library(u: &mut User) {
    let c = u.size.to_pos2() / 2.0;
    u.click(c + vec2(-50.0, 200.0));
    u.hold(Modifiers::SHIFT);
    u.click(c + vec2(80.0, 200.0));
    u.hold(Modifiers::NONE);
    u.wait(0.2);
    u.shot("cursors");
    go(u, 4);
    u.shot("library");
    for id in [
        "part.new",
        "part.wizard",
        "part.import",
        "part.pins",
        "part.libraries",
    ] {
        u.app.action(id);
        u.wait(0.3);
        u.shot(id);
    }
}
fn rest(u: &mut User) {
    go(u, 0);
    u.app.command("app.preferences");
    for page in ["General", "Libraries", "Assistant", "Shortcuts"] {
        u.wait(0.2);
        u.click_text(page);
        u.shot(&format!("preferences-{page}"));
    }
    u.press(Key::Escape);
    u.app.command("app.assistant");
    u.wait(0.3);
    u.shot("assistant");
    use cc_agent::Entry;
    let tool = |title: &str, status: &str| {
        Entry::Tool(cc_agent::Call {
            title: title.into(),
            status: status.into(),
            ..Default::default()
        })
    };
    u.app.s.chat.entries = vec![
        Entry::User("Add a decoupling capacitor to U1 and route the board.".into()),
        Entry::Agent("I will place **C3** next to the supply pin, then run the router.\n\n- 100 nF, 0402\n- net `VCC`".into()),
        tool("schematic.place", "completed"),
        tool("route.auto", "failed"),
        Entry::Agent("Two connections are still open.".into()),
        Entry::Notice("The agent stopped: connection closed".into()),
    ];
    u.wait(0.2);
    u.shot("conversation");
    chat::wants(&mut u.app.s.chat, "Write to board.kicad_pcb");
    u.wait(0.2);
    u.shot("permission");
    u.app.command("app.assistant");
    u.app.s.saved_revision = u.app.s.session.revision();
    u.app.command("project.new");
    u.wait(0.3);
    u.shot("empty-project");
    for (w, name) in WORKSPACES.iter().enumerate().skip(1) {
        go(u, w);
        u.shot(&format!("empty-{name}"));
    }
    go(u, 0);
    u.app.s.run("variant.set", json!({"name": "Lite"}));
    u.app.command("project.sample");
    u.wait(0.3);
    u.shot("unsaved");
    u.press(Key::Escape);
    u.app.command("project.open");
    u.wait(0.3);
    u.shot("open");
    u.press(Key::Escape);
    u.app.command("app.home");
    u.wait(0.3);
    u.shot("start");
    u.press(Key::Escape);
}
/// Every text that is cut off without a sign: it runs out of the place it is drawn in, or of the window.
fn cut(u: &User) -> Vec<String> {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, u.size);
    let mut out = Vec::new();
    for (text, ink, clip) in &u.texts {
        let seen = clip.intersect(screen);
        // Lists scroll up and down, so only the sides count; what is out of view as a whole was scrolled away.
        let inside = seen.y_range().contains(ink.center().y) && seen.intersects(*ink);
        if inside && (ink.left() < seen.left() - 1.0 || ink.right() > seen.right() + 1.0) {
            out.push(text.clone());
        }
    }
    out
}
#[test]
fn no_text_is_cut_off_in_a_small_window() {
    let mut u = user(vec2(1280.0, 720.0), false);
    for (w, name) in WORKSPACES.iter().enumerate() {
        go(&mut u, w);
        for tab in 0..u.app.tabs(w).len() {
            u.app.tab = tab;
            u.wait(0.05);
            assert_eq!(cut(&u), [""; 0], "{name}, tab {tab}");
        }
    }
    go(&mut u, 0);
    let at = u.pt(u.symbol("R1").at);
    u.click(at);
    assert_eq!(cut(&u), [""; 0], "a selected part");
    u.app.command("app.assistant");
    u.wait(0.2);
    assert_eq!(cut(&u), [""; 0], "the assistant");
}
#[test]
fn toolbar_icons_are_known_and_mean_one_thing() {
    let s = crate::pcb::tests::pictures::routed();
    for (w, name) in WORKSPACES.iter().enumerate() {
        for tab in tabs(&s, w) {
            let mut seen = std::collections::BTreeMap::new();
            for b in tab.sections.iter().flat_map(|x| &x.buttons) {
                // The label is the tooltip.
                assert!(
                    !b.label.trim().is_empty(),
                    "{name}: {} has no tooltip",
                    b.id
                );
                assert!(
                    cc_look::icons::names().contains(&&*b.icon),
                    "{name}: {}",
                    b.icon
                );
                if let Some(other) = seen.insert(&b.icon, &b.id) {
                    panic!(
                        "{name}, {}: {other} and {} share {}",
                        tab.title, b.id, b.icon
                    );
                }
            }
        }
    }
}
fn tour(size: Vec2, light: bool) {
    let mut u = user(size, light);
    schematic(&mut u);
    simulate(&mut u);
    library(&mut u);
    board(&mut u);
    rest(&mut u);
}
#[test]
#[ignore = "only pictures"]
fn dark_1280() {
    tour(vec2(1280.0, 720.0), false);
}
#[test]
#[ignore = "only pictures"]
fn light_1440() {
    tour(vec2(1440.0, 900.0), true);
}
#[test]
#[ignore = "only pictures"]
fn dark_1920() {
    tour(vec2(1920.0, 1080.0), false);
}
#[test]
#[ignore = "only pictures; needs a project with real parts"]
fn real_project() {
    let dir = std::env::var_os("CC_PROJECT");
    let Some(dir) = dir.map(PathBuf::from).filter(|d| d.is_dir()) else {
        println!("CC_PROJECT names no folder");
        return;
    };
    let mut u = user(vec2(1440.0, 900.0), false);
    assert!(u.app.open_project(&dir));
    go(&mut u, 0);
    u.shot("schematic");
    let sub = u.sheet().children.first().map(|c| c.sheet);
    if let Some(id) = sub {
        u.app.s.schematic.sheet = id;
        u.app.s.schematic.fitted = false;
        u.wait(0.3);
        u.shot("child");
    }
    u.app.action("tool.table");
    u.wait(0.3);
    u.shot("table");
    u.press(Key::Escape);
    go(&mut u, 1);
    u.shot("pcb");
    u.click_text("Nets");
    settle(&mut u);
    u.shot("nets");
    u.click_text("Checks");
    settle(&mut u);
    u.shot("checks");
    u.key(Modifiers::COMMAND, Key::A);
    u.shot("all");
    go(&mut u, 3);
    settle(&mut u);
    u.shot("3d");
    u.app.command("app.theme");
    go(&mut u, 0);
    u.shot("light");
    go(&mut u, 1);
    u.shot("pcb-light");
}
#[test]
#[ignore = "only pictures, with the installed libraries"]
fn parts() {
    for (light, size) in [(false, vec2(1280.0, 720.0)), (true, vec2(1440.0, 900.0))] {
        let mut u = user(size, light);
        let ctx = u.ctx.clone();
        u.app.read_libraries(&ctx);
        go(&mut u, 0);
        // The tab of the left dock, not the workspace.
        let tab = u.texts.iter().rfind(|t| t.0 == "Library");
        let tab = tab.map(|t| t.1.center());
        tab.into_iter().for_each(|at| u.click(at));
        u.shot("reading");
        while u.app.s.libraries.busy() {
            std::thread::sleep(std::time::Duration::from_millis(10));
            u.frame(vec![]);
        }
        u.app.s.parts.search_for("ne555p pins:8");
        settle(&mut u);
        u.shot("found");
        u.click_text("Package, pins");
        settle(&mut u);
        u.shot("narrow");
        go(&mut u, 4);
        u.click_text("With 3D body");
        u.click_text("Installed");
        settle(&mut u);
        u.shot("installed");
        u.app.action("part.new");
        u.app.action("part.wizard");
        settle(&mut u);
        for family in ["Molded body (tantalum, SMA)", "SOT-223", "QFN", "BGA"] {
            let now = u.texts.iter().any(|t| t.0 == "Chip (R, C, L)");
            let old = if now { "Chip (R, C, L)" } else { "Package" };
            u.click_text(old);
            u.wait(0.2);
            u.click_text(family);
            settle(&mut u);
            u.shot(family.split([' ', ',']).next().unwrap());
            u.app.action("part.wizard");
            u.wait(0.2);
            u.app.action("part.wizard");
            settle(&mut u);
        }
        u.app.action("part.libraries");
        settle(&mut u);
        u.shot("my-libraries");
    }
}
/// The pictures of the guide that need no more than an example; copy them to `docs/guide/images`.
#[test]
#[ignore = "only pictures"]
fn guide() {
    let mut u = user(vec2(1280.0, 720.0), false);
    u.app.window = Some(Window::Start(Vec::new()));
    u.wait(0.3);
    u.shot("start");
    u.app.window = None;
    assert!(u.app.open_example(0));
    go(&mut u, 0);
    let resistor = u.sheet().symbols.iter().find(|y| y.1.designator == "R1");
    let id = *resistor.unwrap().0;
    u.app.s.schematic.selected = vec![Item::Symbol(u.app.s.schematic.sheet, id)];
    u.wait(0.3);
    u.shot("schematic");
    u.app.action("tool.table");
    u.wait(0.3);
    u.shot("parts-table");
    u.press(Key::Escape);
    go(&mut u, 2);
    u.app.command("sim.run");
    settle(&mut u);
    u.shot("simulation");
    assert!(u.app.open_example(2));
    go(&mut u, 1);
    let b = u.app.s.session.project().board.clone().unwrap();
    let q = b.footprints.iter().find(|f| f.1.designator == "Q1");
    u.app.s.board.selected = vec![Item::Footprint(*q.unwrap().0)];
    u.wait(0.3);
    u.shot("board");
    u.app.s.board.selected.clear();
    for (id, name) in [
        ("window.stackup", "layer-stack"),
        ("window.output", "export"),
    ] {
        u.app.action(id);
        settle(&mut u);
        u.shot(name);
        u.press(Key::Escape);
    }
    go(&mut u, 3);
    u.shot("board-3d");
    go(&mut u, 4);
    u.app.action("part.new");
    u.app.action("part.wizard");
    settle(&mut u);
    u.shot("footprint-wizard");
}
/// The parts that come with the program, as somebody without any library sees them.
#[test]
#[ignore = "only pictures"]
fn own_parts() {
    let mut u = user(vec2(1440.0, 900.0), true);
    go(&mut u, 0);
    u.app.action("tool.part");
    settle(&mut u);
    u.shot("all");
    for (i, query) in [
        "npn",
        "irlz44n",
        "capacitor",
        "screw terminal",
        "usb-c",
        "esp32",
        "lm358",
        "74hc595",
        "rp2040",
        "stm32f103",
        "ne555",
        "ams1117-3.3",
        "push button",
        "relay",
        "ss34",
        "electrolytic",
        "crystal 4",
        "pin header 2x05",
        "potentiometer",
    ]
    .iter()
    .enumerate()
    {
        u.app.s.parts.search_for(query);
        settle(&mut u);
        u.shot(&query.replace(' ', "-"));
        u.click_text("Place");
        let (x, y) = (i as i64 % 5 * 32 - 64, i as i64 / 5 * 26 - 40);
        let sheet = u.app.s.schematic.sheet;
        let id = u.app.s.parts.selected.clone().unwrap().id;
        let at = cc_model::Pt::new(x * 1_270_000, y * 1_270_000);
        let q = serde_json::json!({"part": id, "at": at, "sheet": sheet});
        u.app.s.run("schematic.place", q);
        u.press(Key::Escape);
    }
    u.app.s.schematic.fitted = false;
    settle(&mut u);
    u.shot("sheet");
    u.app
        .s
        .run("board.update_from_schematic", serde_json::json!({}));
    go(&mut u, 1);
    u.shot("board");
    go(&mut u, 3);
    u.shot("3d");
}
