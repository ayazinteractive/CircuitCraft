//! Sessions of a user at the PCB workspace, with the mouse and the keyboard only.
//! To look at them: `PCB_PICTURES=<folder> cargo test -p cc-app --lib pcb::tests::sessions`
use super::hand::Hand;
use super::*;

fn sample() -> Hand {
    let mut h = Hand::pcb(AppState::new(Session::new(samples::divider())));
    h.settle();
    h
}
fn unrouted(h: &Hand) -> usize {
    h.s.board.rats.as_ref().unwrap().len()
}
/// The directions of all tracks are multiples of 45°.
fn tidy(b: &Board) -> bool {
    b.tracks.values().all(|t| {
        let Seg::Line { a, b } = t.seg else {
            return true;
        };
        let (x, y) = ((b.x.0 - a.x.0).abs(), (b.y.0 - a.y.0).abs());
        x < 3 || y < 3 || (x - y).abs() < 3
    })
}
#[test]
fn a_part_is_turned_and_flipped_during_the_drag() {
    let mut h = sample();
    let from = h.at("R1");
    h.grab(from.0, from.1);
    h.to(20.0, 10.0);
    h.key(Key::R);
    h.key(Key::F);
    h.to(22.0, 12.0);
    h.shot("drag");
    assert!(h.sees("at 22.00, 12.00   R: rotate   F: flip"));
    h.up();
    let f = h.part("R1");
    assert_eq!((h.at("R1"), f.rot.0, f.back), ((22.0, 12.0), 90_000, true));
    // One drag is one step.
    h.chord(Modifiers::COMMAND, Key::Z);
    let f = h.part("R1");
    assert_eq!((h.at("R1"), f.rot.0, f.back), (from, 0, false));
    assert!(!h.s.session.can_undo());
    // Escape takes the turn back too, and keeps the selection.
    h.grab(from.0, from.1);
    h.to(20.0, 10.0);
    h.key(Key::R);
    h.key(Key::Escape);
    h.up();
    assert_eq!((h.at("R1"), h.part("R1").rot.0), (from, 0));
    assert_eq!(h.s.board.selected.len(), 1);
    // A locked part says why it stays.
    h.press("Locked");
    h.grab(from.0, from.1);
    h.to(20.0, 10.0);
    assert!(h.sees("Locked. Right click to unlock it."), "{}", h.all());
    h.up();
    assert_eq!((h.at("R1"), h.s.board.selected.len()), (from, 1));
    h.right(from.0, from.1);
    h.press("Unlock");
    assert!(!h.part("R1").locked);
}
#[test]
fn a_board_gets_its_size_a_rounded_corner_and_a_cut_out() {
    let mut p = samples::divider();
    p.board = None;
    let mut h = Hand::pcb(AppState::new(Session::new(p)));
    h.press("Create board from schematic");
    h.settle();
    h.fill("Width", "42");
    h.press("Set the outline");
    h.settle();
    let size = |h: &Hand| {
        let (lo, hi) = board::outline_size(h.board()).unwrap();
        (hi - lo, h.board().outline.len())
    };
    assert_eq!(size(&h), (Pt::mm(42.0, 40.0), 4));
    h.fill("Corner radius", "2");
    assert_eq!(size(&h), (Pt::mm(42.0, 40.0), 8), "{}", h.said);
    // The size changes, the rounding stays.
    h.fill("Height", "30");
    assert_eq!(size(&h), (Pt::mm(42.0, 30.0), 8));
    h.settle();
    h.shot("rounded");
    // By hand, with one arc.
    h.act("tool.outline");
    h.click(0.0, 0.0);
    h.click(37.0, 0.0);
    h.key(Key::A);
    h.click(40.0, 3.0);
    h.key(Key::A);
    h.click(40.0, 30.0);
    h.click(0.0, 30.0);
    h.shot("outline");
    h.click(0.0, 0.0);
    assert_eq!(
        (size(&h), h.s.board.tool.as_str()),
        ((Pt::mm(40.0, 30.0), 5), "select")
    );
    let arcs = h.board().outline.iter();
    let arcs = arcs.filter(|d| matches!(d.kind, DrawingKind::Seg(Seg::Arc { .. })));
    assert_eq!(arcs.count(), 1);
    h.act("tool.cutout");
    let cuts = |h: &Hand| {
        h.board()
            .drawings
            .values()
            .filter(|d| d.layer == EDGE)
            .count()
    };
    for x in [36.0, 20.0] {
        for q in [(x, 20.0), (x + 8.0, 20.0), (x + 8.0, 25.0)] {
            h.click(q.0, q.1);
        }
        h.key(Key::Enter);
        assert_eq!(cuts(&h), usize::from(x < 30.0), "{}", h.said);
        // The refused one can still be changed.
        assert_eq!(h.s.board.draft.is_empty(), x < 30.0);
        h.key(Key::Escape);
    }
    h.settle();
    h.shot("cutout");
}
#[test]
fn a_track_starts_anywhere_and_replaces_the_old_one() {
    let mut h = sample();
    let (a, z) = (h.pad("R1", "2"), h.pad("R2", "1"));
    let before = unrouted(&h);
    h.key(Key::T);
    h.click(a.0, a.1);
    // Straight first: the usual way would run over the diode.
    h.key(Key::Space);
    h.click(z.0, z.1);
    h.key(Key::Space);
    let direct = h.board().tracks.len();
    h.settle();
    assert_eq!(unrouted(&h), before - 1, "{}", h.said);
    // Another way: the first one goes, in the same step.
    h.click(a.0, a.1);
    h.click(20.0, 4.0);
    h.click(30.0, 4.0);
    h.shot("reroute");
    h.click(z.0, z.1);
    h.settle();
    assert_eq!(
        (unrouted(&h), h.board().tracks.len()),
        (before - 1, 5),
        "{}",
        h.said
    );
    h.chord(Modifiers::COMMAND, Key::Z);
    assert_eq!(h.board().tracks.len(), direct);
    h.chord(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    h.settle();
    // From the middle of a track, on the net of that track, although another layer is active.
    h.s.board.active = B_CU;
    h.click(25.0, 4.0);
    assert_eq!(h.s.board.active, F_CU);
    let d = h.pad("D1", "2");
    h.click(d.0, d.1);
    h.settle();
    assert!(
        h.board()
            .tracks
            .values()
            .all(|t| t.net == Some(NetName("out".into())))
    );
    assert_eq!(unrouted(&h), before - 2, "{}", h.said);
    assert!(h.s.board.findings.is_empty() && tidy(h.board()));
    // A corner on copper of another net is refused in words.
    h.click(a.0, a.1);
    let other = h.pad("R1", "1");
    h.click(other.0, other.1);
    assert!(
        h.said.contains("on net in, this track on out"),
        "{}",
        h.said
    );
}
#[test]
fn pushing_says_what_is_in_the_way_before_the_click() {
    let mut h = sample();
    h.s.prefs.push = true;
    let (a, z) = (h.pad("R1", "1"), h.pad("R1", "2"));
    h.key(Key::T);
    h.click(a.0, a.1);
    h.to(z.0 + 2.0, z.1);
    for _ in 0..500 {
        h.frame(vec![]);
        if h.s.board.blocked.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    h.wait(1);
    assert!(h.sees("Blocked by pad 2 of R1"), "{}", h.all());
    h.shot("blocked");
    // The path is refused, its corners stay.
    h.double(z.0 + 2.0, z.1);
    assert!(h.board().tracks.is_empty() && !h.s.board.draft.is_empty());
}
#[test]
fn tracks_and_vias_are_dragged_with_what_hangs_on_them() {
    let mut h = sample();
    let (a, z) = (h.pad("R1", "1"), h.pad("V1", "1"));
    h.key(Key::T);
    h.click(a.0, a.1);
    h.click(14.0, 6.0);
    h.to(8.0, 6.0);
    h.key(Key::V);
    assert_eq!((h.s.board.active, h.board().vias.len()), (B_CU, 1));
    // The start is not on this side.
    h.click(a.0, a.1);
    assert!(h.said.contains("That copper is on F.Cu"), "{}", h.said);
    h.click(z.0, z.1);
    h.key(Key::Escape);
    h.settle();
    let open = unrouted(&h);
    h.grab(11.0, 6.0);
    h.to(11.0, 4.0);
    h.shot("slide-track");
    h.up();
    h.settle();
    assert_eq!(
        (unrouted(&h), h.s.board.selected.len()),
        (open, 1),
        "{}",
        h.said
    );
    let moved = |t: &Track| matches!(t.seg, Seg::Line { a, b } if a.y == b.y && a.y == Nm::mm(4.0));
    assert!(h.board().tracks.values().any(moved) && tidy(h.board()));
    // The via is still where it was; now it goes, and both layers follow.
    h.grab(8.0, 6.0);
    h.to(6.0, 7.0);
    h.shot("slide-via");
    h.close("slide-via-close", (8.0, 7.0), 3.0);
    h.up();
    h.settle();
    let at = h.board().vias.values().next().unwrap().at;
    assert_eq!((at, unrouted(&h)), (Pt::mm(6.0, 7.0), open));
    assert!(tidy(h.board()) && h.s.board.findings.is_empty());
    h.chord(Modifiers::COMMAND, Key::Z);
    h.chord(Modifiers::COMMAND, Key::Z);
    assert_eq!(h.board().vias.values().next().unwrap().at, Pt::mm(8.0, 6.0));
}
#[test]
fn zones_are_poured_again_in_the_step_of_the_edit() {
    let mut h = sample();
    h.act("tool.zone");
    for q in [(1.0, 1.0), (39.0, 1.0), (39.0, 29.0), (1.0, 29.0)] {
        h.click(q.0, q.1);
    }
    h.key(Key::Enter);
    h.key(Key::Escape);
    h.settle();
    let fill = |h: &Hand| h.board().zones.values().next().unwrap().fill.clone();
    let (steps, before) = (h.s.session.undo_depth(), fill(&h));
    let from = h.at("R1");
    h.drag(from, (from.0, from.1 - 3.0));
    // While it is poured nothing asks for it.
    assert!(!h.sees("Refill zones"));
    h.settle();
    assert!(!stale(h.board()) && fill(&h) != before);
    assert_eq!(h.s.session.undo_depth(), steps + 1);
    h.chord(Modifiers::COMMAND, Key::Z);
    h.settle();
    assert!(h.at("R1") == from && fill(&h) == before && h.s.session.can_redo());
    // A click on the copper selects the zone, a drag there still draws a box.
    h.click(20.0, 25.0);
    assert!(matches!(h.s.board.selected.as_slice(), [Item::Zone(_)]));
    h.drag((12.0, 4.0), (21.0, 11.0));
    assert!(matches!(
        h.s.board.selected.as_slice(),
        [Item::Footprint(_)]
    ));
    assert_eq!(fill(&h), before);
}
#[test]
fn a_finding_is_found_and_the_files_are_written_twice() {
    let mut h = sample();
    let (a, z) = (h.at("R1"), h.at("D1"));
    h.drag(a, z);
    h.settle();
    let errors = h.s.board.findings.len();
    assert!(
        errors > 0 && h.sees(&format!("DRC: {errors} error")),
        "{}",
        h.all()
    );
    let row = h.texts.iter().find(|t| t.0.starts_with("DRC:")).unwrap();
    h.click_at(row.1.center());
    h.wait(2);
    let first = h.s.board.findings[0].message.clone();
    let row = h.texts.iter().filter(|t| t.1.right() < 240.0);
    let row = row.filter(|t| !t.0.is_empty() && first.starts_with(t.0.trim_end_matches('…')));
    let at = row
        .map(|t| t.1.center())
        .next()
        .expect("the finding is listed");
    h.click_at(at);
    h.wait(2);
    assert!(h.s.board.finding.is_some() && h.sees("Between"));
    h.shot("finding");
    h.chord(Modifiers::COMMAND, Key::Z);
    h.settle();
    assert!(h.sees("DRC passed"));

    let dir = std::env::temp_dir().join(format!("cc-hand-{}", std::process::id()));
    h.act("window.output");
    h.wait(12);
    let r = h.find("Folder");
    h.click_at(egui::pos2(r.right() + 200.0, r.center().y));
    h.type_in(&dir.display().to_string());
    h.key(Key::Enter);
    // The sample is not routed, so it asks first.
    h.press("Export everything");
    h.press("Export anyway");
    assert!(h.sees("files written to"), "{}", h.all());
    h.press("Export everything");
    h.press("Export anyway");
    h.press("Replace the files");
    h.shot("written");
    assert!(h.sees("files written to") && dir.join("gerber").is_dir());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn a_trackpad_pans_and_a_wheel_zooms() {
    let mut h = sample();
    h.to(20.0, 15.0);
    let v = h.s.board.view;
    let pad = egui::MouseWheelSource::Trackpad;
    h.scroll(egui::vec2(30.0, 40.0), pad);
    let now = h.s.board.view;
    assert_eq!(now.scale, v.scale);
    assert!(now.center.0 < v.center.0 && now.center.1 < v.center.1);
    h.scroll(egui::vec2(0.0, 100.0), egui::MouseWheelSource::Wheel);
    assert!(h.s.board.view.scale > v.scale);
}
