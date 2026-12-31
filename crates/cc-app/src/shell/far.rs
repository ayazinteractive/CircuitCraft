//! Sessions far from the usual: large and foreign projects, jobs that lose their project.
use super::drive::User;
use super::*;
use cc_model::{Pt, io, samples};
use egui::{Key, vec2};
use serde_json::Value;

/// Shows every workspace; the slowest frame in seconds.
fn tour(u: &mut User) -> f64 {
    let mut worst: f64 = 0.0;
    for (w, name) in WORKSPACES.iter().enumerate() {
        (u.app.workspace, u.app.tab) = (w, 0);
        // What is computed once and kept.
        u.wait(0.2);
        for _ in 0..5 {
            let begin = std::time::Instant::now();
            u.at += vec2(3.0, 2.0);
            u.frame(vec![egui::Event::PointerMoved(u.at)]);
            let took = begin.elapsed().as_secs_f64();
            worst = worst.max(took);
        }
        u.shot(name);
    }
    u.app.workspace = 0;
    u.wait(0.1);
    worst
}
#[test]
fn twenty_sheets_and_long_names() {
    let mut u = User::new(samples::divider());
    let g = 1_270_000;
    let long = "A very long name with ünïcödé 電源 🙂 ".repeat(6);
    let mut cmds = Vec::new();
    for i in 0..20_i64 {
        let q = json!({"name": format!("{long}{i}"), "at": Pt::new(40 * g, i * 12 * g)});
        cmds.push(("schematic.sheet_add".to_string(), q));
    }
    let made = u.app.s.batch(&cmds).unwrap();
    let mut cmds = Vec::new();
    let sheets: Vec<_> = u.sheet().children.iter().map(|c| c.sheet).collect();
    assert_eq!((made.len(), sheets.len()), (20, 20));
    for (n, sheet) in sheets.iter().enumerate() {
        for i in 0..15 {
            let at = Pt::new((8 * i) * g, 0);
            let part = ["R", "C"][i as usize % 2];
            let q = json!({"part": part, "at": at, "sheet": sheet});
            cmds.push(("schematic.place".to_string(), q));
        }
        let at = u.sheet().children[n].at;
        let q = json!({"sheet": sheet, "name": format!("{long}port"), "at": at});
        cmds.push(("schematic.sheet_port".to_string(), q));
    }
    u.app.s.batch(&cmds).unwrap();
    u.app.command("board.update_from_schematic");
    u.wait(0.2);
    let board = u.app.s.session.project().board.as_ref().unwrap();
    assert!(board.footprints.len() >= 300);
    let slowest = tour(&mut u);
    assert!(slowest < 0.5, "a frame took {slowest} s");
    let dir = std::env::temp_dir().join(format!("cc-far-{}", std::process::id()));
    u.app.s.path = Some(dir.join("big"));
    u.cmd(Key::S);
    let back = io::load(&dir.join("big")).unwrap();
    assert_eq!(back.sheets, u.app.s.session.project().sheets);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
#[ignore = "needs the installed KiCad templates"]
fn kicad_projects_open_and_can_be_edited() {
    let top = "/Applications/KiCad/KiCad.app/Contents/SharedSupport/template";
    for d in std::fs::read_dir(top).into_iter().flatten().flatten() {
        let files = std::fs::read_dir(d.path()).into_iter().flatten().flatten();
        let mut files = files.map(|f| f.path());
        let Some(pro) = files.find(|p| p.extension().is_some_and(|e| e == "kicad_pro")) else {
            continue;
        };
        let mut u = User::new(samples::divider());
        let ok = u.app.open_project(&pro);
        eprintln!("{} {ok} {:?}", pro.display(), u.app.s.notice);
        if !ok {
            continue;
        }
        u.wait(0.2);
        u.press(Key::Escape);
        u.wait(0.2);
        assert!(u.app.window.is_none(), "{:?}", u.app.window);
        let start = u.app.s.session.project().clone();
        eprintln!("tour {}", tour(&mut u));
        u.app.workspace = 1;
        u.wait(0.2);
        for key in [Key::A, Key::R, Key::R, Key::Z] {
            if key == Key::R {
                u.press(key);
            } else {
                u.cmd(key);
            }
        }
        while u.app.s.session.can_undo() {
            u.app.command("edit.undo");
        }
        assert!(start == *u.app.s.session.project(), "{}", pro.display());
        let dir = std::env::temp_dir().join(format!("cc-kicad-{}", std::process::id()));
        io::save(&start, &dir).unwrap();
        assert_eq!(io::load(&dir).unwrap().sheets, start.sheets);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
/// A job that ends after its project was replaced changes nothing, and the next job starts.
#[test]
fn a_job_does_not_follow_into_another_project() {
    let mut u = User::new(samples::divider());
    for job in ["route.auto", "sim.run", "drc.run"] {
        for cancel in [false, true] {
            u.app.command(job);
            if cancel && let Some(w) = &u.app.s.work {
                w.cancel.cancel();
            }
            u.app.s.saved_revision = u.app.s.session.revision();
            u.app.command("project.new");
            let fresh = u.app.s.session.project().clone();
            for _ in 0..500 {
                u.frame(vec![]);
                if u.app.s.work.is_none() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(u.app.s.work.is_none(), "{job} does not end");
            assert!(fresh == *u.app.s.session.project(), "{job} changed it");
            assert!(!u.app.s.dirty(), "{job}");
            u.app.command("project.sample");
            u.wait(0.1);
        }
    }
}
#[test]
fn a_part_draft_is_not_lost_by_a_project_switch() {
    let mut u = User::new(samples::divider());
    u.app.workspace = LIBRARY;
    u.wait(0.1);
    u.app.action("part.pin");
    u.wait(0.1);
    assert_eq!(library::unsaved(&u.app.s).len(), 1);
    u.app.command("project.new");
    u.wait(0.1);
    assert_eq!(library::unsaved(&u.app.s).len(), 1, "{:?}", u.notice());
    // Asked again at once, the user means it.
    u.app.command("project.new");
    u.wait(0.1);
    assert!(library::unsaved(&u.app.s).is_empty());
}
/// Another theme, another size and another key while a wire is being drawn.
#[test]
fn preferences_change_in_the_middle_of_a_wire() {
    let mut u = User::new(samples::divider());
    u.press(Key::W);
    let a = u.canvas().left_bottom() + vec2(40.0, -90.0);
    u.click(a);
    assert_eq!(u.app.s.schematic.draft.len(), 1);
    u.cmd(Key::Comma);
    u.wait(0.1);
    assert_eq!(u.app.s.schematic.draft.len(), 1);
    u.app.command("app.theme");
    let key = egui::KeyboardShortcut::new(egui::Modifiers::NONE, Key::F7);
    u.app.s.prefs.set_key("schematic.wire", Some(key)).unwrap();
    u.press(Key::Escape);
    u.size = vec2(900.0, 600.0);
    u.wait(0.3);
    assert_eq!(u.app.s.schematic.draft.len(), 1, "the wire is still there");
    let wires = u.sheet().wires.len();
    let end = u.canvas().left_bottom() + vec2(200.0, -90.0);
    u.double_click(end);
    assert_eq!(u.sheet().wires.len(), wires + 1);
    u.press(Key::Escape);
    u.press(Key::Escape);
    u.press(Key::F7);
    assert_eq!(u.app.s.schematic.tool, "wire");
    u.cmd(Key::Z);
    u.cmd(Key::Z);
    assert_eq!(u.sheet().wires.len(), wires);
}
/// A net that crosses two sheets keeps its connection when a port gets another name, and undo gives all of it back.
#[test]
fn ports_and_variants_are_undone_whole() {
    let mut u = User::new(samples::divider());
    let g = 1_270_000;
    let root = u.app.s.schematic.sheet;
    let start = u.app.s.session.project().clone();
    let run = |u: &mut User, id: &str, q: Value| u.app.s.run(id, q).unwrap();
    for n in ["A", "B"] {
        let y = if n == "A" { 20 } else { 40 };
        run(
            &mut u,
            "schematic.sheet_add",
            json!({"name": n, "at": Pt::new(40 * g, y * g)}),
        );
        let child = u.sheet().children.last().unwrap().clone();
        run(
            &mut u,
            "schematic.sheet_port",
            json!({"sheet": child.sheet, "name": "信号", "at": child.at}),
        );
    }
    run(&mut u, "variant.set", json!({"name": "Größe L"}));
    let variant = *u.app.s.session.project().variants.keys().next().unwrap();
    run(&mut u, "variant.activate", json!({"id": variant}));
    let r1 = u.sheet().symbols.iter().find(|s| s.1.designator == "R1");
    let r1 = *r1.unwrap().0;
    let q = json!({"id": variant, "symbols": [r1], "fitted": false});
    run(&mut u, "variant.assign", q);
    u.app.action("tool.table");
    u.wait(0.2);
    let end = u.app.s.session.project().clone();
    let steps = u.app.s.session.undo_depth();
    for _ in 0..steps {
        u.cmd(Key::Z);
    }
    assert!(*u.app.s.session.project() == start);
    for _ in 0..steps {
        u.key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Z);
    }
    assert!(*u.app.s.session.project() == end);
    assert_eq!(u.app.s.schematic.sheet, root);
}
/// The assistant beside the start page has a menu as well; it may not keep the Escape of the window that opens above it.
#[test]
fn a_menu_beside_the_start_page_does_not_hold_a_window() {
    let mut u = User::new(samples::divider());
    u.app.command("app.home");
    u.app.command("app.assistant");
    u.wait(0.2);
    u.click_text("Make edits");
    assert!(egui::Popup::is_any_open(&u.ctx));
    u.cmd(Key::O);
    assert!(matches!(u.app.window, Some(Window::Open { .. })));
    u.press(Key::Escape);
    assert!(u.app.window.is_none(), "{:?}", u.app.window);
}
