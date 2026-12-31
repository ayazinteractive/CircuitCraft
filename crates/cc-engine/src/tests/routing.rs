//! The router on boards with real pours, spokes and teardrops. What is open is counted from the copper each time.
use super::*;
use std::collections::BTreeMap;
#[allow(dead_code)]
#[path = "../../../cc-route/src/bench/boards.rs"]
mod boards;

/// Open connections without the teardrops, and the DRC findings by kind, `starved-thermal` apart.
fn state(s: &Session) -> State {
    let mut p = (**s.project()).clone();
    let mut kinds = BTreeMap::new();
    for f in cc_drc::Drc::new(&p).check(&Cancel::default()) {
        *kinds.entry(f.code).or_default() += 1;
    }
    let starved = kinds.remove("starved-thermal").unwrap_or(0);
    let b = p.board.as_mut().unwrap();
    b.zones.retain(|_, z| z.priority < cc_drc::TEARDROP);
    (cc_net::ratsnest(b).len(), kinds, starved)
}
fn drops(s: &Session) -> usize {
    let zones = s.project().board.as_ref().unwrap().zones.values();
    zones.filter(|z| z.priority >= cc_drc::TEARDROP).count()
}
fn fails(v: &Value) -> usize {
    let nets = v["failed"].as_array().unwrap();
    // Both lists come from one count.
    let open = v["open"].as_array().unwrap();
    assert_eq!(nets.is_empty(), open.is_empty(), "{v}");
    nets.len()
}
/// Routes, adds teardrops, then improves and rips. Nothing may open a connection or break a rule on the way.
fn go_through(name: &str, p: Project) -> usize {
    let mut s = Session::new(p);
    run(&mut s, "pour.fill", json!({}));
    let clean = state(&s);
    let first = run(&mut s, "route.auto", json!({}));
    let mut was = state(&s);
    println!(
        "{name}: {} open, {} starved, failed {}",
        was.0, was.2, first["failed"]
    );
    assert_eq!(first["unrouted"], json!(was.0), "{name}");
    assert_eq!(fails(&first) == 0, was.0 == 0, "{name}: {first}");
    assert_eq!(bad(&was, &clean), Vec::<String>::new(), "{name}");
    let left = was.0;
    run(&mut s, "route.teardrops", json!({"enable": true}));
    run(&mut s, "pour.fill", json!({}));
    assert!(drops(&s) > 0, "{name}");
    for step in [
        json!({"improve": true}),
        json!({"rip": true}),
        json!({"improve": true}),
    ] {
        was = again(name, &mut s, step, &was);
    }
    left
}
type State = (usize, BTreeMap<String, usize>, usize);
/// The rules that are broken more often than before.
fn bad(now: &State, was: &State) -> Vec<String> {
    let more = |c: &&String| now.1[*c] > was.1.get(*c).copied().unwrap_or(0);
    now.1.keys().filter(more).cloned().collect()
}
/// One `route.auto` on a board with teardrops, checked against the copper.
fn again(name: &str, s: &mut Session, step: Value, was: &State) -> State {
    let old = s.project().clone();
    let r = run(s, "route.auto", step.clone());
    let now = state(s);
    println!(
        "  {step}: {} open, {} starved, {} drops, {}",
        now.0,
        now.2,
        drops(s),
        r["messages"]
    );
    assert!(
        now.0 <= was.0,
        "{name} {step}: {} open, not {}",
        now.0,
        was.0
    );
    assert_eq!(r["unrouted"], json!(now.0), "{name} {step}");
    assert_eq!(fails(&r) == 0, now.0 == 0, "{name} {step}: {r}");
    assert_eq!(bad(&now, was), Vec::<String>::new(), "{name} {step}");
    assert!(drops(s) > 0, "{name} {step}");
    // One step back and forth.
    let new = s.project().clone();
    run(s, "edit.undo", json!({}));
    assert_eq!(s.project().board, old.board, "{name} {step}");
    run(s, "edit.redo", json!({}));
    assert_eq!(s.project().board, new.board, "{name} {step}");
    // The pours are up to date: filling again changes no connection.
    run(s, "pour.fill", json!({}));
    assert_eq!(state(s), now, "{name} {step}");
    now
}
/// The left half with teardrops first, then the rest: what is there gets in the way and has to move.
fn in_stages(name: &str, p: Project) {
    let all = p.board.iter().flat_map(|b| b.footprints.values());
    let mut xs: Vec<i64> = all.map(|f| f.at.x.0).collect();
    xs.sort_unstable();
    let x = xs[xs.len() / 2];
    let far = 500_000_000;
    let ring = [(-far, -far), (x, -far), (x, far), (-far, far)].map(|(x, y)| Pt::new(x, y));
    let mut s = Session::new(p);
    println!("{name}, in stages");
    run(&mut s, "pour.fill", json!({}));
    run(&mut s, "route.auto", json!({"area": ring}));
    run(&mut s, "route.teardrops", json!({"enable": true}));
    run(&mut s, "pour.fill", json!({}));
    let mut was = state(&s);
    for step in [json!({}), json!({"rip": true}), json!({"improve": true})] {
        was = again(name, &mut s, step, &was);
    }
    assert_eq!(was.0, 0, "{name}");
}
#[test]
fn boards_with_teardrops_stay_connected() {
    assert_eq!(go_through("tight usb", boards::tight_usb()), 0);
    assert_eq!(go_through("usb", boards::usb(0.2, None)), 0);
    assert_eq!(go_through("bga", boards::bga()), 0);
    in_stages("bga", boards::bga());
}
#[test]
#[ignore = "slow without --release"]
fn all_benchmarks_with_teardrops_stay_connected() {
    let usb = [("UDP", "UDM"), ("DP", "DM")];
    let two = boards::mcu(&[F_CU, B_CU]);
    let mut all: Vec<(&str, Project)> = boards::boards().into();
    all.push(("mcu 2 pairs", boards::with_pairs(two, &usb, 0.2)));
    let four = boards::mcu(boards::FOUR);
    all.push(("mcu 4 pairs", boards::with_pairs(four, &usb, 0.2)));
    let balls =
        |n, pitch, ball, rings| boards::balls(n, pitch, ball, rings, boards::FOUR, boards::fine());
    all.push(("bga256", balls(16, 0.8, 0.4, 4)));
    all.push(("bga100", balls(10, 0.65, 0.3, 3)));
    let open: Vec<(&str, usize)> = (all.into_iter())
        .map(|(n, p)| {
            in_stages(n, p.clone());
            (n, go_through(n, p))
        })
        .filter(|x| x.1 > 0)
        .collect();
    assert_eq!(open, vec![]);
}
/// Set `CC_BOARDS` to a directory with projects; each one is routed from scratch.
#[test]
#[ignore = "needs CC_BOARDS, slow without --release"]
fn real_boards_stay_connected() {
    let Some(dir) = std::env::var_os("CC_BOARDS") else {
        return;
    };
    for name in ["a", "b", "e", "f", "j", "k"] {
        let path = std::path::Path::new(&dir).join(name);
        if !path.exists() {
            println!("{name}: absent");
            continue;
        }
        let mut s = Session::new(Project::default());
        run(&mut s, "project.open", json!({"path": path}));
        let mut p = (**s.project()).clone();
        let b = p.board.as_mut().unwrap();
        b.tracks.clear();
        b.vias.clear();
        in_stages(name, p.clone());
        go_through(name, p.clone());
        if name == "e" {
            let pairs = [("UDP", "UDM"), ("DP", "DM")];
            let p = boards::with_pairs(p, &pairs, 0.15);
            in_stages("e, pairs", p.clone());
            go_through("e, pairs", p);
        }
    }
}
/// Tracks that only a teardrop holds together: they are open, and the router says and mends it.
#[test]
fn a_teardrop_is_no_connection() {
    let mut s = Session::new(boards::tight_usb());
    run(&mut s, "route.auto", json!({}));
    run(&mut s, "route.teardrops", json!({"enable": true}));
    run(&mut s, "pour.fill", json!({}));
    // Without the tracks the teardrops are left over, as after `route.unroute`.
    run(&mut s, "route.unroute", json!({}));
    let r = run(&mut s, "route.auto", json!({}));
    assert_eq!((state(&s).0, fails(&r)), (0, 0));
    assert!(r["teardrops"].as_u64().unwrap() > 0 && drops(&s) > 0);
}
#[test]
fn a_net_with_teardrops_moves_and_stays_joined() {
    let mut s = Session::new(boards::in_the_way());
    run(&mut s, "route.teardrops", json!({"enable": true}));
    run(&mut s, "pour.fill", json!({}));
    assert_eq!(drops(&s), 2);
    let was = state(&s);
    let r = run(&mut s, "route.auto", json!({}));
    assert_eq!((state(&s).0, fails(&r)), (1, 1));
    let now = again("in the way", &mut s, json!({"rip": true}), &was);
    assert_eq!(now.0, 0);
    assert_eq!(drops(&s), 4);
}
