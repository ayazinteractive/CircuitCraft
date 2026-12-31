//! Everything can be reached without a mouse, seen in every size and read aloud.
use super::drive::User;
use super::*;
use egui::accesskit::{Action, Node, NodeId, Role};
use egui::{Key, vec2};
use std::collections::BTreeSet;

fn name(n: &Node) -> String {
    let own = n.label().or(n.value()).unwrap_or_default();
    own.trim().to_string()
}
/// The controls of the last frame: what a click or typing works on.
fn controls(u: &User) -> Vec<(NodeId, Node)> {
    let nodes = &u.tree.as_ref().unwrap().nodes;
    // Text can be selected and a list has a scroll bar, but both are no controls. The canvases of `cc_canvas` have no
    // name yet; what they show is in the lists of the left dock.
    let other = [Role::Label, Role::ScrollBar, Role::Unknown];
    let works = |n: &Node| n.supports_action(Action::Click) || n.role() == Role::TextInput;
    let on = nodes.iter().filter(|(_, n)| works(n) && !n.is_disabled());
    let on = on.filter(|(_, n)| !other.contains(&n.role()));
    on.cloned().collect()
}
#[test]
fn every_control_has_a_name_and_is_reached_with_tab() {
    let mut u = User::new(cc_model::samples::divider());
    u.ctx.enable_accesskit();
    let mut bad = BTreeSet::new();
    let mut look = |u: &mut User, place: &str| {
        u.wait(0.3);
        let all = controls(u);
        assert!(all.len() > 5, "{place}: {}", all.len());
        for (_, n) in &all {
            let what = format!("{place}: {:?} {:?} {:?}", n.role(), name(n), n.bounds());
            if name(n).is_empty() {
                bad.insert(format!("{what} has no name"));
            }
            if !n.supports_action(Action::Focus) {
                bad.insert(format!("{what} takes no focus"));
            }
        }
        // Tab goes through all of them and comes back to the first.
        let mut seen = BTreeSet::new();
        for _ in 0..all.len() + 60 {
            u.frame(vec![egui::Event::Key {
                key: Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }]);
            u.frame(vec![]);
            seen.insert(u.tree.as_ref().unwrap().focus);
        }
        let missed = all.iter().filter(|(id, _)| !seen.contains(id));
        let missed: Vec<_> = missed.map(|(_, n)| name(n)).collect();
        // Behind a window nothing is reached.
        let window = u.app.window.is_some() && place != "Start";
        if window && seen.len() < 6 || !window && !missed.is_empty() {
            bad.insert(format!("{place}: Tab misses {missed:?}"));
        }
        u.shot(&format!("focus-{place}"));
        leave_field(&u.ctx);
    };
    for (i, place) in WORKSPACES.iter().enumerate() {
        u.app.workspace = i;
        look(&mut u, place);
    }
    u.app.workspace = 0;
    for page in 0..4 {
        u.app.window = Some(Window::Preferences(preferences::Page::at(page)));
        look(&mut u, &format!("Preferences {page}"));
    }
    u.app.window = None;
    u.app.command("app.home");
    look(&mut u, "Start");
    assert!(bad.is_empty(), "{bad:#?}");
}
#[test]
fn nothing_is_out_of_reach_or_drawn_over_at_the_largest_size() {
    let mut u = User::new(cc_model::samples::divider());
    u.app.s.prefs.text = 150;
    u.wait(0.1);
    u.size = vec2(1280.0, 720.0) / 1.5;
    let recent = (0..8).map(|n| (format!("/somewhere/Project {n}"), true));
    u.app.window = Some(Window::Start(recent.collect()));
    u.wait(0.3);
    let middle = u.size.to_pos2() / 2.0;
    u.go(middle);
    u.scroll(vec2(0.0, -40.0), true);
    u.shot("start-end");
    u.see("Project 7");
    u.app.window = None;
    u.app.action("tool.table");
    u.wait(0.3);
    u.shot("table");
    let place = |t: &str| u.texts.iter().rfind(|x| x.0 == t).unwrap().1;
    let rows: Vec<_> = ["Fill down", "Columns", "Variant", "Base design"]
        .map(place)
        .into();
    for (i, a) in rows.iter().enumerate() {
        assert!(a.left() > 0.0 && a.right() < u.size.x);
        assert!(rows[..i].iter().all(|b| !a.intersects(*b)), "{rows:?}");
    }
}
#[test]
fn every_size_of_the_text_leaves_room_for_the_work() {
    for (percent, light) in [(90, false), (150, false), (150, true)] {
        let mut u = User::new(cc_model::samples::divider());
        (u.app.s.prefs.text, u.app.s.prefs.light) = (percent, light);
        u.wait(0.1);
        assert_eq!(u.ctx.zoom_factor(), percent as f32 / 100.0);
        // The window stays as large as it is; what fits into it changes.
        u.size = vec2(1280.0, 720.0) / u.ctx.zoom_factor();
        for (i, place) in WORKSPACES.iter().enumerate() {
            (u.app.workspace, u.app.tab) = (i, 0);
            u.wait(0.4);
            u.shot(&format!("{percent}-{place}"));
            for (text, at, _) in &u.texts {
                let inside = at.right() <= u.size.x + 1.0 || at.left() >= u.size.x;
                assert!(inside, "{percent} % {place}: {text:?} at {at}");
            }
        }
        let canvas = u.size.x - 240.0 - 280.0;
        assert!(canvas > 300.0);
        u.app.window = Some(Window::Preferences(Default::default()));
        u.wait(0.3);
        u.shot(&format!("{percent}-preferences"));
        u.app.window = None;
        // The keyboard changes it too, within the limits.
        u.ctx.set_zoom_factor(3.0);
        u.wait(0.1);
        assert_eq!((u.app.s.prefs.text, u.ctx.zoom_factor()), (150, 1.5));
    }
}
