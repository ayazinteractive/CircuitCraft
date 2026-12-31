//! Sessions about moving, arranging and placing parts, and about nets.
//! To look at them: `PCB_PICTURES=<folder> cargo test -p cc-app --lib pcb::tests::placing`
use super::hand::Hand;
use super::*;

fn open(h: &Hand) -> usize {
    cc_net::ratsnest(h.board()).len()
}
fn routed() -> Hand {
    let mut session = Session::new(samples::divider());
    session.execute("route.auto", &json!({})).unwrap();
    session.forget_history();
    let mut h = Hand::pcb(AppState::new(session));
    h.settle();
    assert_eq!(open(&h), 0);
    h
}
/// A board with real parts, if this machine has it. The files are only read.
fn real() -> Option<Hand> {
    // A larger board to try, if there is one: CC_PROJECT=<project folder>.
    let dir = std::env::var("CC_PROJECT").unwrap_or_default();
    let mut s = Session::new(Project::default());
    if let Err(e) = s.execute("project.open", &json!({"path": dir})) {
        eprintln!("skipped: {}", e.message);
        return None;
    }
    s.execute("pour.fill", &json!({})).unwrap();
    s.forget_history();
    let mut h = Hand::pcb(AppState::new(s));
    h.settle();
    Some(h)
}
#[test]
fn a_dragged_part_takes_its_tracks_along() {
    let mut h = routed();
    let (from, tracks) = (h.at("R1"), h.board().tracks.clone());
    h.grab(from.0, from.1);
    h.to(from.0 + 3.0, from.1 + 2.0);
    h.wait(2);
    // The board shown in mid-drag has every connection, and nothing is changed yet.
    let shown = h.s.board.preview.clone().expect("a preview");
    assert_eq!(cc_net::ratsnest(shown.board.as_ref().unwrap()).len(), 0);
    assert_eq!(h.board().tracks, tracks);
    h.shot("move_1_drag");
    h.up();
    assert!(h.s.board.preview.is_none());
    assert_eq!((h.at("R1"), open(&h)), ((from.0 + 3.0, from.1 + 2.0), 0));
    h.chord(Modifiers::COMMAND, Key::Z);
    assert_eq!((h.at("R1"), &h.board().tracks), (from, &tracks));
    assert!(!h.s.session.can_undo());
    // The arrow keys, R and the X field do the same.
    h.key(Key::ArrowRight);
    h.chord(Modifiers::SHIFT, Key::ArrowDown);
    h.key(Key::R);
    h.fill("X", &format!("{}", from.0 - 1.0));
    assert_eq!((h.at("R1").0, open(&h)), (from.0 - 1.0, 0));
    h.shot("move_2_keys");
    // With Alt the tracks stay, and the program says so.
    let at = h.at("R1");
    let tracks = h.board().tracks.clone();
    h.hold(Modifiers::ALT);
    h.drag(at, (at.0 + 4.0, at.1));
    h.hold(Modifiers::NONE);
    assert_eq!(h.board().tracks, tracks);
    assert!(h.said.contains("stayed where"), "{}", h.said);
    assert!(open(&h) > 0);
}
#[test]
fn a_drag_onto_other_parts_shows_what_is_wrong() {
    let mut h = routed();
    let (a, z) = (h.at("R1"), h.at("R2"));
    h.grab(a.0, a.1);
    h.to(z.0 + 0.5, z.1);
    h.wait(2);
    assert!(h.sees("Lies on R2"), "{}", h.all());
    assert!(!h.s.board.clashes.is_empty());
    h.shot("move_3_clash");
    h.key(Key::Escape);
    h.up();
    h.wait(2);
    assert_eq!(h.at("R1"), a);
    assert!(h.s.board.clashes.is_empty() && h.s.board.overlaps.is_empty());
}
#[test]
fn a_part_falls_in_line_with_its_neighbour() {
    let mut h = Hand::pcb(AppState::new(Session::new(samples::divider())));
    h.settle();
    let z = part(&h.s, "R2");
    // Off the grid, as on boards from elsewhere.
    let off = h.part("R2").at + Pt::new(33_000, 21_000);
    h.s.run("board.move", json!({"id": z, "to": off}));
    h.settle();
    let a = h.at("R1");
    h.grab(a.0, a.1);
    let (x, y) = h.at("R2");
    h.to(x, y + 6.0);
    h.wait(2);
    h.shot("move_4_guides");
    h.up();
    let (one, two) = (h.part("R1").at, h.part("R2").at);
    assert_eq!(one.x, two.x);
}
#[test]
fn real_parts_are_dragged_with_their_tracks() {
    let Some(mut h) = real() else { return };
    let name = "U1";
    let was = open(&h);
    let at = h.at(name);
    h.shot("real_1");
    // By a pad: a track runs through the middle.
    let q = h.pad(name, "2");
    h.grab(q.0, q.1);
    h.to(q.0 + 2.0, q.1 + 3.5);
    h.wait(2);
    h.shot("real_2_drag");
    h.up();
    h.settle();
    h.shot("real_3_done");
    assert!(open(&h) <= was, "{} open, {was} before", open(&h));
    h.chord(Modifiers::COMMAND, Key::Z);
    assert_eq!(h.at(name), at);
}
#[test]
fn new_parts_are_placed_by_hand_and_by_the_program() {
    let Some(mut h) = real() else { return };
    // The board as it is right after the first update from the schematic.
    let edge = h.board().outline.clone();
    let mut p = (**h.s.session.project()).clone();
    p.board = None;
    let mut s = Session::new(p);
    s.execute("board.update_from_schematic", &json!({}))
        .unwrap();
    let mut p = (**s.project()).clone();
    p.board.as_mut().unwrap().outline = edge;
    h = Hand::pcb(AppState::new(Session::new(p)));
    h.settle();
    left::open(&mut h.s, left::Shown::Components);
    h.wait(2);
    let n = h.board().footprints.len();
    assert!(h.sees(&format!("Not on the board ({n})")), "{}", h.all());
    h.shot("place_1_new");
    h.press("Place one by one");
    let first = footprints(&h.s)[0];
    h.to(20.0, 15.0);
    h.wait(2);
    h.key(Key::R);
    h.shot("place_2_pointer");
    h.click(20.0, 15.0);
    let f = &h.board().footprints[&first];
    assert_eq!((f.at, f.rot.0), (Pt::mm(20.0, 15.0), 90_000));
    assert_eq!(h.s.session.undo_depth(), 1, "one step");
    assert_ne!(
        footprints(&h.s)[0],
        first,
        "the next one hangs on the pointer"
    );
    h.key(Key::Escape);
    assert_eq!(h.s.board.tool, "select");
    h.key(Key::Escape);
    assert!(h.s.board.selected.is_empty());
    // What is selected in the schematic comes first, and alone.
    let waiting = parts::unplaced(&h.s);
    let id = waiting[3];
    let symbol = h.board().footprints[&id].symbol.unwrap();
    let sheet = h.s.session.project().root;
    h.s.schematic.selected = vec![Item::Symbol(sheet, symbol)];
    h.act("tool.place");
    assert_eq!((footprints(&h.s), parts::waiting()), (vec![id], 0));
    h.key(Key::Escape);
    h.key(Key::Escape);
    // A cancelled job changes nothing.
    h.act("board.place");
    parts::cancel();
    let before = h.s.session.project().clone();
    while parts::busy().is_some() {
        h.wait(1);
    }
    assert!(Arc::ptr_eq(&before, h.s.session.project()), "{}", h.said);
    h.act("board.place");
    for _ in 0..4000 {
        if parts::busy().is_none() {
            break;
        }
        h.wait(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(h.said.contains("a starting point"), "{}", h.said);
    assert_eq!(*parts::unplaced(&h.s), []);
    assert_eq!(h.s.session.undo_depth(), 2);
    h.settle();
    h.shot("place_3_auto");
}
#[test]
fn nets_have_a_table_a_look_and_lengths() {
    let Some(mut h) = real() else { return };
    let q = json!({"name": "Signals", "nets": ["3V3", "5V", "SENSE"], "limits": {}});
    h.s.session.execute("class.set", &q).unwrap();
    h.settle();
    left::open(&mut h.s, left::Shown::Nets);
    h.wait(2);
    h.shot("nets_1_table");
    for head in ["Net", "Class", "Pads", "Open"] {
        assert!(h.sees(head), "{head}: {}", h.all());
    }
    let mut names = h.board().tracks.values().filter_map(|t| t.net.clone());
    let net = names.find(|n| n.0.len() > 2 && n.0 != "GND").unwrap();
    // Pads and tracks carry the name too; the table is on the left.
    let row = h
        .texts
        .iter()
        .find(|t| t.0 == net.0 && t.1.left() < 240.0)
        .unwrap()
        .1
        .center();
    h.click_at(row);
    h.wait(2);
    assert_eq!(h.s.board.selected, [Item::Net(net.clone())]);
    h.shot("nets_2_picked");
    h.s.prefs.nets.insert(
        net.0.clone(),
        crate::prefs::NetLook {
            color: Some(1),
            hide: true,
        },
    );
    h.wait(2);
    assert!(h.s.board.colors.contains_key(&net) && h.s.board.quiet.contains(&net));
    h.key(Key::Escape);
    h.wait(2);
    h.shot("nets_3_colour");
    // Cmd+click on copper picks its net.
    let (id, seg) = (h.board().tracks.iter())
        .find(|(_, t)| t.net.as_ref() == Some(&net) && t.layer == h.s.board.active)
        .map(|(id, t)| (*id, t.seg.clone()))
        .unwrap();
    let Seg::Line { a, b } = seg else { return };
    h.hold(Modifiers::COMMAND);
    h.click(
        (a.x.to_mm() + b.x.to_mm()) / 2.0,
        (a.y.to_mm() + b.y.to_mm()) / 2.0,
    );
    h.hold(Modifiers::NONE);
    assert_eq!(h.s.board.selected, [Item::Net(net.clone())]);
    // And similar tracks from one of them.
    h.s.board.selected = vec![Item::Track(id)];
    h.act("similar.net");
    let same = h
        .board()
        .tracks
        .values()
        .filter(|t| t.net.as_ref() == Some(&net))
        .count();
    assert_eq!(h.s.board.selected.len(), same);
}
#[test]
fn similar_parts_are_selected() {
    let mut h = routed();
    h.s.board.selected = vec![Item::Footprint(part(&h.s, "R1"))];
    h.act("similar.footprint");
    let name = &h.part("R1").footprint.name;
    let same = h
        .board()
        .footprints
        .values()
        .filter(|f| f.footprint.name == *name)
        .count();
    assert!(same > 1);
    assert_eq!(h.s.board.selected.len(), same);
}
#[test]
fn the_rules_window_shows_what_holds_without_a_rule() {
    let mut p = samples::divider();
    p.rules.clear();
    let mut h = Hand::pcb(AppState::new(Session::new(p)));
    h.settle();
    h.act("window.rules");
    h.wait(5);
    assert!(h.sees("Built-in") && h.sees("0.8 / 0.4"), "{}", h.all());
    h.press("Built-in");
    h.shot("rules_built_in");
    h.press("Add");
    let p = h.s.session.project();
    let rule = p.rules.values().next().expect("a rule");
    assert_eq!(
        (&rule.scope, &rule.limits),
        (&Scope::All, &cc_engine::default_limits())
    );
}
#[test]
fn a_right_click_selects_similar_parts_and_moves_them_together() {
    let mut h = routed();
    let at = h.at("R1");
    h.right(at.0, at.1);
    h.shot("menu");
    h.press("Select same footprint");
    let n = h.s.board.selected.len();
    assert!(n > 1);
    let before: Vec<_> = footprints(&h.s)
        .iter()
        .map(|id| h.board().footprints[id].at)
        .collect();
    h.key(Key::ArrowDown);
    let after: Vec<_> = footprints(&h.s)
        .iter()
        .map(|id| h.board().footprints[id].at)
        .collect();
    assert!(
        before
            .iter()
            .zip(&after)
            .all(|(a, z)| *z == *a + Pt::mm(0.0, 0.1))
    );
    h.key(Key::R);
    assert_eq!(open(&h), 0);
    h.shot("group");
}
