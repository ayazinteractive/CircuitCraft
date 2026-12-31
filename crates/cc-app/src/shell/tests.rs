//! The shell without a window.
use super::*;
use egui::{Event, Key, Modifiers, Pos2, Rect, Shape, pos2};
const SCREEN: Rect = Rect {
    min: Pos2::ZERO,
    max: pos2(1280.0, 720.0),
};
fn app() -> App {
    let session = cc_engine::Session::new(cc_model::samples::divider());
    let mut app = App::new(AppState::new(session), Store::open(None).0);
    app.s.chat.agents = Some(Vec::new());
    app
}
/// Every text drawn in one frame: the text, its box and the clip box.
fn frame(app: &mut App, ctx: &egui::Context, events: Vec<Event>) -> Vec<(String, Rect, Rect)> {
    fn walk(shape: &Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect)>) {
        match shape {
            Shape::Vec(list) => list.iter().for_each(|s| walk(s, clip, out)),
            Shape::Text(t) => {
                let ink = t.galley.rect.translate(t.pos.to_vec2());
                out.push((t.galley.text().to_owned(), ink, clip));
            }
            _ => {}
        }
    }
    let input = egui::RawInput {
        screen_rect: Some(SCREEN),
        events,
        focused: true,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let mut out = Vec::new();
    for s in &output.shapes {
        walk(&s.shape, s.clip_rect, &mut out);
    }
    out
}
fn click(app: &mut App, ctx: &egui::Context, pos: Pos2) -> Vec<(String, Rect, Rect)> {
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(app, ctx, vec![Event::PointerMoved(pos)]);
    frame(app, ctx, vec![button(true)]);
    frame(app, ctx, vec![button(false)]);
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![])
}
fn press(app: &mut App, ctx: &egui::Context, key: Key, modifiers: Modifiers) {
    let key = Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    frame(app, ctx, vec![key]);
    frame(app, ctx, vec![]);
}
/// The Library with one unsaved pin added to a part.
fn app_with_draft(ctx: &egui::Context) -> App {
    let mut app = app();
    app.workspace = LIBRARY;
    frame(&mut app, ctx, vec![]);
    library::action(&mut app.s, "part.pin");
    frame(&mut app, ctx, vec![]);
    assert_eq!(library::unsaved(&app.s).len(), 1);
    app
}
#[test]
fn library_undo_and_save_go_to_the_part_draft() {
    let ctx = egui::Context::default();
    let mut app = app_with_draft(&ctx);
    // An older project step must not be touched while the draft has history.
    let size = json!({"width": 60_000_000, "height": 50_000_000});
    app.s.run("board.outline", size).unwrap();
    let before = app.s.session.project().clone();
    press(&mut app, &ctx, Key::Z, Modifiers::COMMAND);
    assert!(library::unsaved(&app.s).is_empty());
    press(&mut app, &ctx, Key::Z, Modifiers::COMMAND);
    assert_eq!(*app.s.session.project(), before);
    let redo = Modifiers::COMMAND | Modifiers::SHIFT;
    press(&mut app, &ctx, Key::Z, redo);
    assert_eq!(library::unsaved(&app.s).len(), 1);
    assert_eq!(*app.s.session.project(), before);
    press(&mut app, &ctx, Key::S, Modifiers::COMMAND);
    let done = library::unsaved(&app.s).is_empty();
    assert!(done, "{:?}", app.toast);
    assert_ne!(*app.s.session.project(), before);
    assert_eq!(app.s.path, None);
    // Without draft changes the project gets the undo.
    press(&mut app, &ctx, Key::Z, Modifiers::COMMAND);
    assert_eq!(*app.s.session.project(), before);
}
#[test]
fn unsaved_draft_stops_close_and_new() {
    let ctx = egui::Context::default();
    let mut app = app_with_draft(&ctx);
    assert!(!app.s.dirty());
    let close = |app: &mut App| {
        let mut input = egui::RawInput::default();
        let view = input.viewports.entry(input.viewport_id).or_default();
        view.events.push(egui::ViewportEvent::Close);
        let mut out = ctx.run_ui(input, |ui| app.guard_close(ui.ctx()));
        out.textures_delta.clear();
        let sent = &out.viewport_output[&egui::ViewportId::ROOT].commands;
        sent.contains(&egui::ViewportCommand::CancelClose)
    };
    assert!(close(&mut app));
    assert_eq!(app.window, Some(Window::Unsaved(Next::Close)));
    for _ in 0..2 {
        assert!(!app.s.replace("project.new", json!({})));
        assert!(app.s.notice.take().unwrap().contains("Library"));
    }
    // One answer is enough.
    frame(&mut app, &ctx, vec![]);
    let texts = frame(&mut app, &ctx, vec![]);
    assert!(
        texts
            .iter()
            .any(|t| t.0.contains("Not saved in the Library: "))
    );
    click(&mut app, &ctx, at(&texts, "Discard changes"));
    assert!(library::unsaved(&app.s).is_empty() && !close(&mut app));
}
/// F1 and the Preferences list a key only if something listens to it.
#[test]
fn every_key_that_is_shown_works_in_its_workspace() {
    let keys = prefs::Prefs::default();
    let shown = prefs::ids().filter_map(|(id, _)| Some((id, keys.key(id)?)));
    let mut deaf = Vec::new();
    for (id, key) in shown {
        // The window system turns these into events of their own.
        if ["edit.copy", "edit.paste", "edit.cut"].contains(&id) {
            continue;
        }
        let places: &[usize] = match prefs::workspace(id) {
            Some(0) => &[0],
            Some(1) => &[1],
            _ if id.starts_with("edit.d") => &[0, 1],
            _ => &[0, 1, 2, 3, 4],
        };
        for place in places {
            let mut u = super::drive::User::new(cc_model::samples::divider());
            u.app.workspace = *place;
            u.wait(0.05);
            u.frame(vec![Event::Key {
                key: key.logical_key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: key.modifiers,
            }]);
            if !u.ignored.is_empty() {
                deaf.push(format!("{id} in {}", WORKSPACES[*place]));
            }
        }
    }
    assert!(deaf.is_empty(), "{deaf:?}");
    let mut u = super::drive::User::new(cc_model::samples::divider());
    u.press(Key::F8);
    assert!(u.notice().contains("oard"), "{}", u.notice());
}
#[test]
fn the_window_closes_while_the_search_is_open() {
    let (mut app, ctx) = (app(), egui::Context::default());
    frame(&mut app, &ctx, vec![]);
    app.command("app.search");
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let mut close = || {
        let mut input = egui::RawInput::default();
        let view = input.viewports.entry(input.viewport_id).or_default();
        view.events.push(egui::ViewportEvent::Close);
        let mut out = ctx.run_ui(input, |ui| app.draw(ui));
        out.textures_delta.clear();
        let sent = &out.viewport_output[&egui::ViewportId::ROOT].commands;
        !sent.contains(&egui::ViewportCommand::CancelClose)
    };
    // The first request may still end the typing; the program asks again by itself.
    assert!(close() || close());
}
#[test]
fn a_letter_as_a_shortcut_does_not_run_while_typing() {
    let mut u = super::drive::User::new(cc_model::samples::divider());
    let g = egui::KeyboardShortcut::new(Modifiers::NONE, Key::G);
    u.app.s.prefs.set_key("app.home", Some(g)).unwrap();
    u.cmd(Key::F);
    u.type_text("gg");
    assert!(u.app.window.is_none(), "{:?}", u.app.window);
    u.press(Key::Escape);
    u.press(Key::Escape);
    u.press(Key::G);
    assert!(matches!(u.app.window, Some(Window::Start(_))));
}
#[test]
fn typing_in_the_filter_sets_no_shortcut() {
    let mut u = super::drive::User::new(cc_model::samples::divider());
    u.app.window = Some(Window::Preferences(preferences::Page::at(3)));
    u.wait(0.3);
    u.click_text("Start page");
    u.see("Press a key");
    u.click_text("Filter commands");
    u.type_text("wire");
    assert!(
        u.app.s.prefs.shortcuts.is_empty(),
        "{:?}",
        u.app.s.prefs.shortcuts
    );
    u.see("Draw wire");
}
fn at(texts: &[(String, Rect, Rect)], what: &str) -> Pos2 {
    let hit = texts.iter().rev().find(|(t, ..)| t == what);
    hit.unwrap_or_else(|| panic!("{what} is not drawn"))
        .1
        .center()
}
/// Whole texts only: inside their clip box and inside the screen.
fn assert_whole<'a>(texts: impl IntoIterator<Item = &'a (String, Rect, Rect)>, place: &str) {
    for (text, ink, clip) in texts {
        let room = clip.intersect(SCREEN).expand(1.0);
        assert!(
            room.contains_rect(*ink),
            "{place}: {text:?} {ink:?} {clip:?}"
        );
    }
}
#[test]
fn bars_fit_the_smallest_window_in_every_workspace() {
    for (workspace, name) in WORKSPACES.iter().enumerate() {
        for tab in 0..6 {
            let (mut app, ctx) = (app(), egui::Context::default());
            (app.workspace, app.tab, app.s.chat.open) = (workspace, tab, true);
            frame(&mut app, &ctx, vec![]);
            let texts = frame(&mut app, &ctx, vec![]);
            assert_whole(texts.iter().filter(|t| t.1.top() < 80.0), name);
        }
    }
}
#[test]
fn the_top_bar_switches_workspaces_and_hides_docks() {
    let (mut app, ctx) = (app(), egui::Context::default());
    frame(&mut app, &ctx, vec![]);
    let texts = frame(&mut app, &ctx, vec![]);
    let bar: Vec<_> = texts
        .iter()
        .filter(|t| WORKSPACES.contains(&t.0.as_str()) && t.1.top() < 40.0)
        .collect();
    assert_eq!(bar.len(), 5, "{bar:?}");
    assert_whole(bar.iter().copied(), "top bar");
    let library = bar.iter().find(|t| t.0 == "Library").unwrap().1.center();
    click(&mut app, &ctx, library);
    assert_eq!(app.workspace, LIBRARY);
    press(&mut app, &ctx, Key::Num1, Modifiers::COMMAND);
    press(&mut app, &ctx, Key::Num2, Modifiers::COMMAND);
    let p = app.store.prefs();
    assert_eq!((p.left_dock, p.right_dock), (false, false));
}
#[test]
fn unsaved_changes_are_saved_discarded_or_kept() {
    let dir = std::env::temp_dir().join(format!("cc-shell-{}", std::process::id()));
    for (answer, name, saved) in [
        ("Cancel", "divider", false),
        ("Discard changes", "Untitled", false),
        ("Save", "Untitled", true),
    ] {
        let (mut app, ctx) = (app(), egui::Context::default());
        app.s.session = cc_engine::Session::new({
            let mut p = cc_model::samples::divider();
            p.name = "divider".into();
            p
        });
        app.s.path = Some(dir.join("p"));
        std::fs::create_dir_all(&dir).unwrap();
        let size = json!({"width": 60_000_000, "height": 50_000_000});
        app.s.run("board.outline", size).unwrap();
        app.command("project.new");
        for _ in 0..2 {
            frame(&mut app, &ctx, vec![]);
        }
        let texts = frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, at(&texts, answer));
        let kept = app.s.session.project().name == "divider";
        assert_eq!(kept, name == "divider", "{answer}");
        assert_eq!(app.window, None);
        assert_eq!(dir.join("p").exists(), saved, "{answer}");
        assert_eq!(app.s.dirty(), kept);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn windows_fit_and_close() {
    let (mut app, ctx) = (app(), egui::Context::default());
    for id in ["project.open", "app.preferences"] {
        app.command(id);
        // Do not list the real projects folder.
        if let Some(Window::Open { found, .. }) = &mut app.window {
            *found = (0..40).map(|n| format!("/projects/{n}")).collect();
        }
        frame(&mut app, &ctx, vec![]);
        frame(&mut app, &ctx, vec![]);
        let title = if id == "app.preferences" {
            "Preferences"
        } else {
            "Open project"
        };
        let texts = frame(&mut app, &ctx, vec![]);
        assert!(SCREEN.contains(at(&texts, title)));
        click(&mut app, &ctx, pos2(20.0, 700.0));
        assert_eq!(app.window, None);
    }
    app.window = Some(Window::Start(vec![
        ("/projects/one".into(), true),
        ("/projects/gone".into(), false),
    ]));
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![]);
    }
    let texts = frame(&mut app, &ctx, vec![]);
    let window = [
        "New project",
        "LED blinker",
        "Blinker board",
        "Open…",
        "Recent projects",
        "one",
        "/projects (not found)",
    ];
    for text in window {
        at(&texts, text);
    }
    let shown = texts.iter().filter(|t| window.contains(&t.0.as_str()));
    assert_whole(shown, "start");
    press(&mut app, &ctx, Key::Escape, Modifiers::NONE);
    assert_eq!(app.window, None);
}
#[test]
fn every_page_of_the_preferences_fits() {
    for page in 0..4 {
        let (mut app, ctx) = (app(), egui::Context::default());
        app.window = Some(Window::Preferences(preferences::Page::at(page)));
        app.s.prefs.folders.symbols = (0..30).map(|n| format!("/parts/{n}").into()).collect();
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        let texts = frame(&mut app, &ctx, vec![]);
        // The window is 720 x 480 in the middle; whatever scrolls is clipped inside it.
        let inside = Rect::from_center_size(SCREEN.center(), egui::vec2(722.0, 482.0));
        let buttons = ["Add folder", "Read again", "Reset all", "Light", "Dark"];
        for t in texts.iter().filter(|t| buttons.contains(&t.0.as_str())) {
            assert!(
                inside.contains_rect(t.1) && t.2.contains_rect(t.1),
                "{page} {t:?}"
            );
        }
    }
}
#[test]
fn shortcuts_can_be_changed_and_conflicts_are_reported() {
    let (mut app, ctx) = (app(), egui::Context::default());
    press(&mut app, &ctx, Key::Comma, Modifiers::COMMAND);
    let page = |app: &mut App| match &mut app.window {
        Some(Window::Preferences(page)) => page.clone(),
        other => panic!("no preferences: {other:?}"),
    };
    let listen = |app: &mut App| {
        if let Some(Window::Preferences(page)) = &mut app.window {
            page.listening = Some("app.search");
        }
    };
    listen(&mut app);
    press(&mut app, &ctx, Key::Z, Modifiers::COMMAND);
    let now = page(&mut app);
    assert!(now.problem.unwrap().contains("Undo") && now.listening.is_none());
    listen(&mut app);
    press(&mut app, &ctx, Key::P, Modifiers::COMMAND);
    assert_eq!(app.s.prefs.shortcuts["app.search"], "Cmd+P");
    press(&mut app, &ctx, Key::Escape, Modifiers::NONE);
    assert_eq!(app.window, None);
    // With another key for the search, S is free as well.
    press(&mut app, &ctx, Key::S, Modifiers::NONE);
    assert!(app.palette.is_none());
    press(&mut app, &ctx, Key::P, Modifiers::COMMAND);
    assert!(app.palette.is_some());
    press(&mut app, &ctx, Key::Escape, Modifiers::NONE);
    app.s.prefs.shortcuts.clear();
    press(&mut app, &ctx, Key::S, Modifiers::NONE);
    assert!(app.palette.is_some(), "{:?}", app.toast);
}
#[test]
fn keys_in_a_window_do_not_reach_the_workspace() {
    let (mut app, ctx) = (app(), egui::Context::default());
    frame(&mut app, &ctx, vec![]);
    press(&mut app, &ctx, Key::W, Modifiers::NONE);
    assert_eq!(app.s.schematic.tool, "wire");
    app.s.schematic.tool = "select".into();
    app.window = Some(Window::Start(vec![]));
    press(&mut app, &ctx, Key::W, Modifiers::NONE);
    assert_eq!(app.s.schematic.tool, "select");
}
#[test]
fn theme_button_is_remembered() {
    let (mut app, ctx) = (app(), egui::Context::default());
    app.s.prefs.light = true;
    frame(&mut app, &ctx, vec![]);
    assert!(!Tokens::get(&ctx).dark);
    assert!(app.store.prefs().light);
}
#[test]
fn a_workspace_can_open_another_one() {
    use crate::state::Workspace;
    let (mut app, ctx) = (app(), egui::Context::default());
    app.workspace = 1;
    let p = app.s.session.project().clone();
    let (id, f) = p.board.as_ref().unwrap().footprints.iter().next().unwrap();
    app.s.board.selected = vec![cc_model::Item::Footprint(*id)];
    app.action("show.schematic");
    frame(&mut app, &ctx, vec![]);
    assert_eq!((app.workspace, app.s.go), (0, None));
    let picked = cc_model::Item::Symbol(p.root, f.symbol.unwrap());
    assert_eq!(app.s.schematic.selected, [picked]);
    for (to, name) in [
        (Workspace::Pcb, "PCB"),
        (Workspace::Simulate, "Simulate"),
        (Workspace::View3d, "3D"),
        (Workspace::Library, "Library"),
    ] {
        app.s.go = Some(to);
        frame(&mut app, &ctx, vec![]);
        assert_eq!(WORKSPACES[app.workspace], name);
    }
}
#[test]
fn the_3d_view_is_remembered() {
    let (mut app, ctx) = (app(), egui::Context::default());
    app.workspace = 3;
    app.s.prefs.mask = 4;
    app.action("view.transparent");
    frame(&mut app, &ctx, vec![]);
    let p = app.store.prefs();
    assert_eq!((p.mask, p.transparent), (4, true));
    assert_eq!(app.s.board3d.mask, cc_canvas::board3d::MaskColor::Red);
    assert!(app.s.board3d.transparent);
}
/// Types into the search and presses Enter.
fn find(app: &mut App, ctx: &egui::Context, text: &str) {
    app.command("app.search");
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![Event::Text(text.into())]);
    press(app, ctx, Key::Enter, Modifiers::NONE);
    assert!(app.palette.is_none(), "{text}");
}
#[test]
fn search_runs_tools_and_finds_parts_and_nets() {
    let (mut app, ctx) = (app(), egui::Context::default());
    app.workspace = LIBRARY;
    find(&mut app, &ctx, "3d fit");
    assert_eq!(app.workspace, 3);
    find(&mut app, &ctx, "preferences");
    assert!(matches!(app.window, Some(Window::Preferences(_))));
    app.window = None;
    let p = app.s.session.project().clone();
    let (sheet, id, part) = p
        .sheets
        .iter()
        .find_map(|(s, x)| x.symbols.iter().next().map(|(id, y)| (*s, *id, y.clone())))
        .unwrap();
    find(&mut app, &ctx, &part.designator);
    let picked = cc_model::Item::Symbol(sheet, id);
    assert_eq!(
        (app.workspace, &app.s.schematic.selected),
        (0, &vec![picked])
    );
    let net = cc_net::extract(&p).0[0].name.clone();
    find(&mut app, &ctx, &net.0);
    assert_eq!(app.s.schematic.selected, [cc_model::Item::Net(net)]);
}
#[test]
fn a_notice_wraps_and_its_button_runs_the_command() {
    let (mut app, ctx) = (app(), egui::Context::default());
    let text = "The project changed during the job, so the result was discarded. ".repeat(3);
    app.s.notice = Some(text.clone());
    app.s.action = Some(("Open it", "app.preferences"));
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let texts = frame(&mut app, &ctx, vec![]);
    let toast = texts.iter().find(|t| t.0 == text).unwrap();
    assert!(toast.1.height() > 20.0, "one line only: {toast:?}");
    assert_whole([toast], "notice");
    click(&mut app, &ctx, at(&texts, "Open it"));
    assert!(matches!(app.window, Some(Window::Preferences(_))) && app.toast.is_none());
}
#[test]
fn required_reads_the_schema() {
    assert_eq!(required(r#"{"required":["path"]}"#), ["path"]);
    assert!(required("{}").is_empty() && required("x").is_empty());
    assert!(runs("project.open") && runs("erc.run") && !runs("schematic.place"));
}
#[test]
fn png_is_written() {
    let path = std::env::temp_dir().join(format!("cc-shot-{}.png", std::process::id()));
    let image = egui::ColorImage::filled([2, 3], egui::Color32::RED);
    write_png(&path, &image).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(&bytes[..4], b"\x89PNG");
}

#[test]
fn a_kicad_project_is_opened_and_saved_as_ours() {
    let (mut app, ctx) = (app(), egui::Context::default());
    let dir = std::env::temp_dir().join(format!("cc-shell-kicad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("lamp.kicad_pcb");
    let board = cc_kicad_text(&mut app, &file);
    assert!(board.contains("kicad_pcb"));
    assert!(app.open_project(&file), "{:?}", app.s.notice);
    // Nothing of ours is on disk yet.
    assert!(app.s.dirty() && app.s.path.is_none() && !app.s.session.can_undo());
    app.s.notes = vec!["A rule area was left out".into()];
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![]);
    }
    let texts = frame(&mut app, &ctx, vec![]);
    at(&texts, "Imported with changes");
    press(&mut app, &ctx, Key::Escape, Modifiers::NONE);
    assert_eq!(app.window, None);
    // The first save asks where; a cancelled dialog saves nothing.
    app.s.picker = Some(|_, _| None);
    app.command("project.save");
    assert!(app.s.dirty() && app.s.path.is_none());
    app.s.picker = Some(|what, _| {
        assert_eq!(what, crate::pick::Pick::SaveAs);
        Some(std::env::temp_dir().join(format!("cc-shell-kicad-{}/ours", std::process::id())))
    });
    app.command("project.save");
    assert_eq!(app.s.path, Some(dir.join("ours")), "{:?}", app.s.notice);
    assert!(!app.s.dirty() && dir.join("ours/project.ccraft").exists());
    // The project file itself opens the folder.
    assert!(app.open_project(&dir.join("ours/project.ccraft")));
    assert_eq!(app.s.path, Some(dir.join("ours")));
    std::fs::remove_dir_all(dir).unwrap();
}
/// Writes the sample's board as KiCad does and marks the sample as saved.
fn cc_kicad_text(app: &mut App, file: &std::path::Path) -> String {
    app.s
        .run("export.kicad_pcb", json!({"path": file}))
        .unwrap();
    app.s.saved_revision = app.s.session.revision();
    std::fs::read_to_string(file).unwrap()
}

#[test]
fn the_autorouter_says_what_is_open_and_why() {
    let (mut app, ctx) = (app(), egui::Context::default());
    // A part that no track can reach.
    app.s.run("board.update_from_schematic", json!({}));
    let far = json!({"id": "R1", "to": {"x": 900_000_000, "y": 900_000_000}});
    app.s.run("board.move", far).unwrap();
    app.command("route.auto");
    for _ in 0..500 {
        frame(&mut app, &ctx, vec![]);
        if app.s.work.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!app.s.unrouted.is_empty(), "{:?}", app.s.notice);
    app.command("app.unrouted");
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![]);
    }
    let texts = frame(&mut app, &ctx, vec![]);
    at(
        &texts,
        "Everything else is routed. These need your attention:",
    );
    assert!(
        texts.iter().any(|t| t.0.contains("R1.")),
        "{:?}",
        app.s.unrouted
    );
}
