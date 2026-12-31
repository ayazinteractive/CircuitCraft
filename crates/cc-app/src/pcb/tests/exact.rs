//! Sessions about exact places, dimensions, thermal vias, and copper that is never left old.
//! To look at them: `PCB_PICTURES=<folder> cargo test -p cc-app --lib pcb::tests::exact`
use super::hand::Hand;
use super::*;

fn sample() -> Hand {
    let mut h = Hand::pcb(AppState::new(Session::new(samples::divider())));
    h.settle();
    h
}
fn poured() -> AppState {
    let mut session = Session::new(samples::divider());
    let ring = [(0.5, 0.5), (39.5, 0.5), (39.5, 29.5), (0.5, 29.5)].map(|q| Pt::mm(q.0, q.1));
    let zone = json!({"net": "0", "layers": [0, 31], "outline": ring});
    session.execute("zone.set", &zone).unwrap();
    session.execute("pour.fill", &json!({})).unwrap();
    session.forget_history();
    local(|l| *l = Local::default());
    AppState::new(session)
}
fn waits(s: &AppState) -> bool {
    stale(s.session.project().board.as_ref().unwrap())
}
fn figures(h: &Hand) -> Vec<String> {
    let b = h.board();
    let own = b.dimensions.iter().flat_map(|d| &d.drawings);
    let text = own.filter_map(|id| match &b.drawings[id].kind {
        DrawingKind::Text { text, .. } => Some(text.clone()),
        _ => None,
    });
    text.collect()
}
/// One tool call of an agent, over the bridge as in the app.
fn assistant(s: &mut AppState, id: &str, q: &Value) {
    use cc_mcp::Host as _;
    let server = cc_mcp::bridge::Server::start(|| {}).unwrap();
    let (addr, token) = (server.addr().to_string(), server.token().to_owned());
    let (id, q) = (id.to_string(), q.clone());
    let agent = std::thread::spawn(move || {
        let mut r = cc_mcp::bridge::Remote::connect(&addr, &token).unwrap();
        r.execute(&id, &q).unwrap()
    });
    while !agent.is_finished() {
        if let Some(r) = server.try_recv() {
            let done = crate::state::Done::Agent;
            s.start(
                "t",
                r.commands.clone(),
                r.batch,
                Default::default(),
                done(r),
            );
        }
        s.poll_work();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    agent.join().unwrap();
}
/// Frames of the app while another workspace is open.
fn elsewhere(s: &mut AppState, done: impl Fn(&AppState) -> bool) {
    let ctx = egui::Context::default();
    for _ in 0..2000 {
        s.poll_work();
        crate::chat::poll(&ctx, s);
        poll(&ctx, s);
        if done(s) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("the zones were not poured");
}
#[test]
fn an_edit_from_anywhere_ends_with_fresh_copper() {
    let mut s = poured();
    let start = s.session.project().clone();
    let id = part(&s, "R1");
    let by = json!({"items": [Item::Footprint(id)], "by": Pt::mm(1.0, -1.0)});
    // As the schematic, a script or a test would, without this workspace.
    s.saved_revision = s.session.revision();
    s.run("board.shift", by.clone()).unwrap();
    s.saved_revision = s.session.revision();
    assert!(waits(&s));
    elsewhere(&mut s, |s| !waits(s));
    assert_eq!(s.session.undo_depth(), 1);
    // The files hold no copper, so the project is still the saved one.
    assert!(!s.dirty());
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(*s.session.project(), start);
    for _ in 0..5 {
        poll(&egui::Context::default(), &mut s);
    }
    assert!(s.session.can_redo());
    // Two steps of the assistant are one step, with their copper.
    for _ in 0..2 {
        assistant(&mut s, "board.shift", &by);
        for _ in 0..20 {
            poll(&egui::Context::default(), &mut s);
        }
        assert!(waits(&s) && s.in_turn() && !s.board.pouring);
    }
    // The chat ends the turn in the first frame in which no agent is answering: stopped, crashed or done.
    elsewhere(&mut s, |s| !waits(s));
    assert_eq!(s.session.undo_depth(), 1);
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(*s.session.project(), start);
}
#[test]
fn a_job_is_not_lost_to_the_pour() {
    let mut s = poured();
    let id = part(&s, "R1");
    let by = json!({"items": [Item::Footprint(id)], "by": Pt::mm(1.0, -1.0)});
    s.run("board.shift", by).unwrap();
    poll(&egui::Context::default(), &mut s);
    assert!(s.board.pouring);
    action(&mut s, "route.auto");
    elsewhere(&mut s, |s| s.work.is_none());
    let note = s.notice.clone().unwrap_or_default();
    assert!(note.starts_with("Routing finished"), "{note}");
}
#[test]
fn a_dimension_is_drawn_by_hand_and_follows_the_part() {
    let mut h = sample();
    h.act("tool.dimension");
    h.press("Shortest distance");
    h.press("Horizontal");
    let to = h.at("R1");
    h.click(0.1, 0.1);
    h.click(to.0 + 0.1, to.1);
    h.to(6.0, -2.5);
    h.wait(2);
    let shown = h.s.board.preview.clone().expect("a preview");
    assert_eq!(shown.board.as_ref().unwrap().dimensions.len(), 1);
    assert!(h.board().dimensions.is_empty());
    h.shot("dimension_1_preview");
    h.click(6.0, -2.5);
    assert_eq!(figures(&h), [format!("{:.2} mm", to.0)], "{}", h.said);
    h.s.board.round = false;
    h.press("Horizontal");
    h.press("Vertical");
    let v = h.at("V1");
    h.click(v.0, v.1);
    h.click(0.0, 0.0);
    h.click(-3.0, 5.0);
    h.key(Key::Escape);
    h.wait(3);
    h.drag(to, (to.0 + 4.0, to.1));
    assert_eq!(figures(&h)[0], format!("{:.2} mm", h.at("R1").0));
    assert!(h.at("R1").0 > to.0 + 3.0, "{:?} {}", h.at("R1"), h.said);
    h.settle();
    let text = *h.board().dimensions[0].drawings.last().unwrap();
    h.s.board.selected = vec![Item::BoardShape(text)];
    h.wait(3);
    assert!(h.sees("the board edge") && h.sees("R1"), "{}", h.all());
    h.shot("dimension_2_selected");
    h.key(Key::Delete);
    assert_eq!(h.board().dimensions.len(), 1);
    h.act("edit.undo");
    assert_eq!(h.board().dimensions.len(), 2);
}
#[test]
fn parts_move_by_numbers_and_stand_in_an_array() {
    let mut h = sample();
    let from = h.at("R1");
    h.s.board.selected = vec![Item::Footprint(part(&h.s, "R1"))];
    h.wait(2);
    h.press("Move by…");
    h.wait(12);
    h.shot("move_by");
    let field = |h: &mut Hand, label: &str, text: &str| {
        let r = h.find(label);
        h.click_at(egui::pos2(r.left() + 250.0, r.center().y));
        h.type_in(text);
        h.key(Key::Enter);
        h.wait(2);
    };
    field(&mut h, "Right", "1.25");
    field(&mut h, "Turn", "45");
    h.press("Move");
    assert_eq!(
        (h.at("R1"), h.part("R1").rot.0),
        ((from.0 + 1.25, from.1), 45_000),
        "{}",
        h.said
    );
    assert!(local(|l| l.window.is_none()));
    // The way back is one step.
    h.act("edit.undo");
    assert_eq!(h.at("R1"), from);

    h.s.run(
        "board.hole",
        json!({"at": Pt::mm(4.0, 26.0), "drill": 3_200_000}),
    )
    .unwrap();
    h.s.board.selected = vec![Item::Footprint(part(&h.s, "H1"))];
    h.act("window.array");
    h.wait(12);
    h.press("Circle");
    h.wait(2);
    h.shot("array");
    h.press("Create");
    assert_eq!(
        h.board()
            .footprints
            .values()
            .filter(|f| f.symbol.is_none())
            .count(),
        8,
        "{}",
        h.said
    );
    assert_eq!(h.s.board.selected.len(), 8);
    h.settle();
    h.shot("array_done");
    h.s.board.selected = ["R1", "D1"]
        .map(|n| Item::Footprint(part(&h.s, n)))
        .to_vec();
    let (a, z) = (h.at("R1"), h.at("D1"));
    h.act("board.swap");
    assert_eq!((h.at("R1"), h.at("D1")), (z, a));
}
#[test]
fn thermal_vias_have_a_button_at_the_part() {
    let mut p = samples::divider();
    let b = p.board.as_mut().unwrap();
    let f = b.footprints.values_mut().find(|f| f.designator == "D1");
    let f = f.unwrap();
    let mut pad = f.footprint.pads[0].clone();
    (pad.number, pad.at, pad.size) = ("9".into(), Pt::mm(0.0, 4.0), Pt::mm(4.0, 3.0));
    f.footprint.pads.push(pad);
    f.nets.insert("9".into(), NetName("0".into()));
    let mut h = Hand::pcb(AppState::new(Session::new(p)));
    h.settle();
    h.s.board.selected = vec![Item::Footprint(part(&h.s, "D1"))];
    h.wait(3);
    assert!(
        h.sees("1.2") && h.sees("0.4") && !h.sees("Mixed"),
        "{}",
        h.all()
    );
    h.press("Place vias");
    assert_eq!(h.board().vias.len(), 6, "{}", h.said);
    assert!(h.said.contains("No copper zone"), "{}", h.said);
    h.settle();
    h.shot("thermal");
    assert!(
        h.s.board
            .findings
            .iter()
            .all(|f| f.severity != Severity::Error)
    );
}
#[test]
fn several_tracks_and_vias_change_at_once_and_a_connection_goes_whole() {
    let mut s = AppState::new(Session::new(samples::divider()));
    s.run("route.auto", json!({})).unwrap();
    let mut h = Hand::pcb(s);
    h.settle();
    let ids: Vec<Item> = h.board().tracks.keys().map(|k| Item::Track(*k)).collect();
    let via = json!({"at": Pt::mm(30.0, 25.0), "net": "0"});
    let via = h.s.run("route.via", via).unwrap()["id"].clone();
    let via: ViaId = serde_json::from_value(via).unwrap();
    h.s.board.selected = ids.iter().cloned().chain([Item::Via(via)]).collect();
    h.wait(3);
    h.shot("copper");
    h.fill("Width", "0.4");
    h.fill("Drill", "0.5");
    assert!(
        h.board().tracks.values().all(|t| t.width.0 == 400_000),
        "{}",
        h.said
    );
    assert_eq!(h.board().vias[&via].drill.0, 500_000);
    // The same items, not drawn again.
    assert_eq!(h.s.board.selected.len(), ids.len() + 1);
    h.s.board.selected = ids[..1].to_vec();
    h.wait(2);
    let before = h.board().tracks.len();
    h.press("Delete connection");
    let gone = before - h.board().tracks.len();
    assert!(gone >= 1 && h.s.board.selected.is_empty(), "{}", h.said);
    h.settle();
    // One for the via alone, and what the connection joined.
    assert!(h.s.board.rats.as_ref().unwrap().len() > 1);
}
