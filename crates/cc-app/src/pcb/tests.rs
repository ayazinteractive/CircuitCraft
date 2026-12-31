use super::tools::{apply, tune_to};
use super::*;
use cc_canvas::board::Event;
use cc_engine::Session;
#[test]
fn sample_board_renders_and_routes() {
    let mut s = AppState::new(Session::new(samples::divider()));
    let ctx = egui::Context::default();
    for id in ["route.unroute", "drc.run", "pour.create", "route.auto"] {
        s.notice = None;
        assert!(action(&mut s, id));
        assert!(
            id == "drc.run" || s.notice.is_none(),
            "{id}: {:?}",
            s.notice
        );
    }
    for _ in 0..500 {
        if s.work.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        s.poll_work();
        let mut out = ctx.run_ui(Default::default(), |ui| show(ui, &mut s));
        out.textures_delta.clear();
    }
    assert!(s.work.is_none());
    let note = s.notice.clone().unwrap_or_default();
    assert!(note.starts_with("Routing finished"), "{note}");
}
const SCREEN: Rect = Rect {
    min: egui::Pos2::ZERO,
    max: egui::pos2(1280.0, 720.0),
};
fn frame(ctx: &egui::Context, s: &mut AppState) -> String {
    let input = egui::RawInput {
        screen_rect: Some(SCREEN),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| show(ui, s));
    out.textures_delta.clear();
    let text = |c: &egui::epaint::ClippedShape| match &c.shape {
        egui::Shape::Text(t) => Some(t.galley.text().to_string()),
        _ => None,
    };
    out.shapes
        .iter()
        .filter_map(text)
        .collect::<Vec<_>>()
        .join("\n")
}
fn settle(ctx: &egui::Context, s: &mut AppState) -> String {
    for _ in 0..1000 {
        frame(ctx, s);
        if local(|l| l.check.is_current(s.session.project())) {
            return frame(ctx, s);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the check did not finish");
}
#[test]
fn check_results_appear_and_go_stale() {
    let mut s = AppState::new(Session::new(samples::divider()));
    let ctx = egui::Context::default();
    settle(&ctx, &mut s);
    action(&mut s, "drc.run");
    // A board far smaller than its parts has findings.
    s.run(
        "board.outline",
        json!({"width": 1_000_000, "height": 1_000_000}),
    );
    action(&mut s, "drc.run");
    let text = settle(&ctx, &mut s);
    let n = s.board.findings.len();
    assert!(n > 0 && text.contains(&verdict(&s)), "{text}");
    assert_eq!(s.notice, Some(verdict(&s)));
    left::show_finding(&mut s, 0);
    let f = s.board.findings[0].clone();
    assert_eq!(s.board.selected, f.subjects[..1]);
    assert!(frame(&ctx, &mut s).contains(&f.code));
    s.run("edit.undo", json!({}));
    // For a moment the old result stays, so nothing flickers; then it is gone.
    local(|l| l.since = Some(-1.0));
    assert!(frame(&ctx, &mut s).contains("Checking…"));
    assert!(s.board.findings.is_empty() && s.board.rats.is_none());
}
#[test]
fn every_tool_and_window_draws() {
    let mut p = samples::divider();
    let net = |n: &str| NetName(n.into());
    for (i, scope) in [Scope::Pair(net("A"), net("B")), Scope::Area(vec![])]
        .into_iter()
        .enumerate()
    {
        let rule = Rule {
            name: format!("Rule {i}"),
            scope,
            limits: Default::default(),
        };
        p.rules.insert(RuleId(i as u128 + 100), rule);
    }
    let mut s = AppState::new(Session::new(p));
    let ctx = egui::Context::default();
    settle(&ctx, &mut s);
    for (id, want) in [
        ("tool.track", "from the design rules"),
        ("tool.pair", "Pair rule"),
        ("tool.tune", "none selected"),
        ("tool.via", "Size"),
        ("tool.zone", "F.Cu"),
        ("tool.keepout", "F.Cu"),
        ("tool.stitch", "Stitch everywhere"),
        ("tool.outline", "Width"),
        ("tool.line", "Line width"),
        ("tool.text", "Height"),
        ("tool.hole", "Diameter"),
        ("tool.measure", "Snap"),
        ("window.rules", "A / B"),
        ("window.stackup", "Track width"),
        ("window.output", "Pick and place"),
    ] {
        assert!(action(&mut s, id), "{id}");
        for _ in 0..3 {
            frame(&ctx, &mut s);
        }
        let text = frame(&ctx, &mut s);
        assert!(text.contains(want), "{id}: {text}");
        local(|l| l.window = None);
    }
}
#[test]
fn keys_follow_the_preferences() {
    let mut s = AppState::new(Session::new(samples::divider()));
    let ctx = egui::Context::default();
    let press = |s: &mut AppState, key| {
        s.board.tool = "select".into();
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            ..Default::default()
        };
        ctx.run_ui(input, |ui| keys(ui, s)).textures_delta.clear();
        s.board.tool.clone()
    };
    assert_eq!(press(&mut s, Key::T), "track");
    s.prefs.shortcuts.insert("route.track".into(), "Q".into());
    assert_eq!(press(&mut s, Key::T), "select");
    assert_eq!(press(&mut s, Key::Q), "track");
    let id = *s
        .session
        .project()
        .board
        .as_ref()
        .unwrap()
        .footprints
        .keys()
        .next()
        .unwrap();
    s.board.selected = vec![Item::Footprint(id)];
    let rot = |s: &AppState| s.session.project().board.as_ref().unwrap().footprints[&id].rot;
    let before = rot(&s);
    press(&mut s, Key::R);
    assert_ne!(rot(&s), before);
}
#[test]
fn hand_tools_work_with_the_real_commands() {
    let mut s = AppState::new(Session::new(samples::divider()));
    let tracks = |s: &AppState| s.session.project().board.as_ref().unwrap().tracks.len();
    let path = vec![Pt::mm(5.0, 22.0), Pt::mm(30.0, 22.0)];
    s.prefs.push = true;
    let track = Event::TrackDone {
        layer: F_CU,
        net: None,
        path: path.clone(),
    };
    apply(&mut s, track);
    assert!(tracks(&s) > 0, "{:?}", s.notice);
    s.run("edit.undo", json!({}));
    let pair = Event::PairDone {
        a: NetName("in".into()),
        b: NetName("out".into()),
        layer: B_CU,
        path,
    };
    apply(&mut s, pair);
    assert!(tracks(&s) >= 2, "{:?}", s.notice);
    assert!(!tune_to(&mut s, "in", Nm(-3)) && s.notice.is_some());
    assert!(tune_to(&mut s, "in", Nm::mm(40.0)), "{:?}", s.notice);
    let length = local(|l| l.tools.tuned.clone()).unwrap().2;
    assert!((length.0 - 40_000_000).abs() <= 100_000, "{length:?}");
}
/// Run with `--release -- --ignored --nocapture`.
#[test]
#[ignore = "timing"]
fn frame_time_with_20000_tracks() {
    let mut p = samples::divider();
    let b = p.board.as_mut().unwrap();
    for i in 0..20_000_u32 {
        let a = Pt::mm(f64::from(i % 200), f64::from(i / 200) * 2.0);
        let track = Track {
            net: Some(NetName(format!("N{}", i / 20))),
            layer: if i % 2 == 0 { F_CU } else { B_CU },
            width: Nm::mm(0.2),
            seg: Seg::Line {
                a,
                b: a + Pt::mm(0.9, 0.5),
            },
            locked: false,
        };
        b.tracks.insert(TrackId(u128::from(i)), track);
    }
    let mut s = AppState::new(Session::new(p));
    local(|l| l.left.tab = left::Shown::Checks);
    let ctx = egui::Context::default();
    // The pointer moves over the board, and the frame ends with the triangles for the graphics card.
    let time = |s: &mut AppState| {
        let mut all: Vec<f64> = (0..60_u8)
            .map(|i| {
                let input = egui::RawInput {
                    screen_rect: Some(SCREEN),
                    events: vec![egui::Event::PointerMoved(egui::pos2(
                        400.0 + f32::from(i) * 5.0,
                        300.0,
                    ))],
                    ..Default::default()
                };
                let one = std::time::Instant::now();
                let mut out = ctx.run_ui(input, |ui| show(ui, s));
                out.textures_delta.clear();
                ctx.tessellate(out.shapes, out.pixels_per_point);
                one.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        all.sort_by(f64::total_cmp);
        format!(
            "median {:.1}, worst {:.1} {:.1} ms",
            all[30], all[59], all[58]
        )
    };
    println!("while checking: {}", time(&mut s));
    let t = std::time::Instant::now();
    settle(&ctx, &mut s);
    println!(
        "check: {:?}, {} findings",
        t.elapsed(),
        s.board.findings.len()
    );
    println!("whole board: {}", time(&mut s));
    let ids: Vec<_> = board_of(&s)
        .tracks
        .keys()
        .take(2000)
        .map(|t| Item::Track(*t))
        .collect();
    s.board.selected = ids;
    println!("2000 tracks selected: {}", time(&mut s));
    s.board.selected.clear();
    s.board.view.scale *= 8.0;
    println!("zoomed in: {}", time(&mut s));
}
fn board_of(s: &AppState) -> &Board {
    s.session.project().board.as_ref().unwrap()
}
fn part(s: &AppState, name: &str) -> FootprintId {
    let mut all = board_of(s).footprints.iter();
    *all.find(|(_, f)| f.designator == name).unwrap().0
}
#[test]
fn a_via_in_mid_track_keeps_the_net_and_changes_the_layer() {
    let mut s = AppState::new(Session::new(samples::divider()));
    let b = board_of(&s);
    let f = &b.footprints[&part(&s, "R1")];
    let start = cc_geom::place(f.footprint.pads[0].at, f.at, f.rot, f.back);
    let net = f.nets[&f.footprint.pads[0].number].clone();
    tools::start(&mut s, "track");
    s.board.draft = vec![start];
    s.board.cursor = Some(start + Pt::mm(0.0, 5.0));
    tools::via_here(&mut s);
    let b = board_of(&s);
    let via = b.vias.values().next().expect("a via");
    assert_eq!(via.net, Some(net.clone()), "{:?}", s.notice);
    assert!(
        b.tracks
            .values()
            .all(|t| t.net == Some(net.clone()) && t.layer == F_CU)
    );
    assert_eq!(
        (s.board.active, s.board.draft.clone()),
        (B_CU, vec![via.at])
    );
    // Track and via are one step.
    s.run("edit.undo", json!({}));
    let b = board_of(&s);
    assert!(b.vias.is_empty() && b.tracks.is_empty());
}
#[test]
fn a_group_turns_around_its_middle() {
    let mut s = AppState::new(Session::new(samples::divider()));
    let ids = ["D1", "R2"].map(|n| part(&s, n));
    let at = |s: &AppState| ids.map(|id| board_of(s).footprints[&id].at);
    let before = at(&s);
    s.board.selected = ids.map(Item::Footprint).to_vec();
    action(&mut s, "rotate");
    let after = at(&s);
    assert_eq!(before[0] + before[1], after[0] + after[1], "{:?}", s.notice);
    assert_eq!(before[0].y, before[1].y);
    assert_eq!(after[0].x, after[1].x);
    s.run("edit.undo", json!({}));
    assert_eq!(at(&s), before);
}
#[test]
fn copies_paste_through_the_clipboard() {
    let mut s = AppState::new(Session::new(samples::divider()));
    let ctx = egui::Context::default();
    s.board.selected = vec![Item::Footprint(part(&s, "R1"))];
    let send = |s: &mut AppState, e| {
        let input = egui::RawInput {
            events: vec![e],
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| keys(ui, s));
        out.textures_delta.clear();
        out.platform_output
            .commands
            .into_iter()
            .find_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t),
                _ => None,
            })
    };
    let clip = send(&mut s, egui::Event::Copy).expect("text on the clipboard");
    let n = board_of(&s).footprints.len();
    send(&mut s, egui::Event::Paste(clip));
    assert_eq!(board_of(&s).footprints.len(), n + 1, "{:?}", s.notice);
    assert_eq!(s.board.selected.len(), 1);
    send(&mut s, egui::Event::Paste("hello".into()));
    assert!(s.notice.take().unwrap().contains("no board items"));
}
#[test]
fn drawn_areas_become_zones_outlines_and_rules() {
    let mut s = AppState::new(Session::new(samples::divider()));
    let ring = vec![
        Pt::mm(1.0, 1.0),
        Pt::mm(39.0, 1.0),
        Pt::mm(39.0, 29.0),
        Pt::mm(1.0, 29.0),
    ];
    for (tool, keepout) in [("zone", false), ("keepout", true)] {
        tools::start(&mut s, tool);
        apply(&mut s, Event::Area(ring.clone()));
        let z = board_of(&s).zones.values().find(|z| z.keepout == keepout);
        assert_eq!(z.map(|z| &z.outline), Some(&ring), "{tool}: {:?}", s.notice);
    }
    tools::start(&mut s, "outline");
    let wide: Vec<_> = ring.iter().map(|q| *q + *q).collect();
    let line = |i: usize| Seg::Line {
        a: wide[i],
        b: wide[(i + 1) % 4],
    };
    apply(&mut s, Event::Edge((0..4).map(line).collect()));
    let size = board::outline_size(board_of(&s));
    assert_eq!(size, Some((wide[0], wide[2])), "{:?}", s.notice);
    tools::start(&mut s, "area");
    apply(&mut s, Event::Area(ring));
    assert_eq!(s.board.tool, "select");
    assert_eq!(local(|l| l.window), Some(Window::Rules));
}

mod drags;
mod exact;
pub(crate) mod hand;
pub(crate) mod pictures;
mod placing;
mod sessions;
#[test]
fn finished_tracks_can_be_improved_and_moved() {
    let mut s = AppState::new(Session::new(cc_model::samples::divider()));
    let run = |s: &mut AppState, id: &str| {
        action(s, id);
        assert!(s.work.is_some(), "{id}");
        while s.work.is_some() {
            s.poll_work();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(
            s.notice
                .take()
                .is_some_and(|n| n.starts_with("Routing finished")),
            "{id}"
        );
    };
    run(&mut s, "route.auto");
    let tracks = s.session.project().board.as_ref().unwrap().tracks.len();
    run(&mut s, "route.improve");
    run(&mut s, "route.rip");
    assert!(
        tracks > 0
            && !s
                .session
                .project()
                .board
                .as_ref()
                .unwrap()
                .tracks
                .is_empty()
    );
}
