//! Vias and tracks dragged by the hand of chance: no drag may add a design rule error.
//! `CC_DRAGS=5000 cargo test -p cc-app --lib tests::drags -- --nocapture` for more of them.
use super::super::tools::slide;
use super::*;
use std::collections::BTreeMap;

fn dice(n: &mut u64) -> u64 {
    *n ^= *n << 13;
    *n ^= *n >> 7;
    *n ^= *n << 17;
    *n >> 8
}
/// Nine parts whose nets go across each other, routed on two layers.
fn crowded(n: &mut u64) -> AppState {
    let mut p = samples::divider();
    let b = p.board.as_mut().unwrap();
    let mut part = b.footprints.values().next().unwrap().clone();
    b.footprints.clear();
    b.tracks.clear();
    part.symbol = None;
    let pad = |i: i64| Pad {
        margin: Default::default(),
        number: i.to_string(),
        at: Pt::mm(if i < 4 { -2.0 } else { 2.0 }, (i % 4) as f64 * 1.6 - 2.4),
        rot: Angle(0),
        size: Pt::mm(1.0, 0.8),
        shape: PadShape::Rect,
        drill: None,
        layers: vec![F_CU],
    };
    part.footprint.pads = (0..8).map(pad).collect();
    part.footprint.drawings.clear();
    for i in 0..9_u32 {
        part.at = Pt::mm(6.0 + f64::from(i % 3) * 14.0, 6.0 + f64::from(i / 3) * 9.0);
        part.rot = Angle(0);
        part.back = i == 4;
        part.designator = format!("U{i}");
        let net = |k: i64| (k.to_string(), NetName(format!("N{}", dice(n) % 24)));
        part.nets = (0..8).map(net).collect::<Vec<_>>().into_iter().collect();
        b.footprints
            .insert(FootprintId(100 + u128::from(i)), part.clone());
    }
    let mut s = AppState::new(Session::new(p));
    s.run(
        "board.outline",
        json!({"width": 40_000_000, "height": 30_000_000}),
    );
    s.run("route.auto", json!({})).unwrap();
    s
}
/// How many errors of each kind.
fn errors(s: &mut AppState) -> BTreeMap<String, usize> {
    let v = s.session.execute("drc.run", &json!({})).unwrap();
    let all: Vec<Finding> = serde_json::from_value(v["findings"].clone()).unwrap();
    let mut out = BTreeMap::new();
    for f in all.into_iter().filter(|f| f.severity == Severity::Error) {
        *out.entry(f.code).or_default() += 1;
    }
    out
}
#[test]
fn random_drags_add_no_error() {
    let count = std::env::var("CC_DRAGS").ok();
    let count: usize = count.and_then(|v| v.parse().ok()).unwrap_or(250);
    let mut n = 0x5eed_1234_5678_u64;
    for push in [true, false] {
        let mut s = crowded(&mut n);
        s.prefs.push = push;
        let first = s.session.clone();
        let start = errors(&mut s);
        assert!(!start.contains_key("short"), "{start:?}");
        assert!(board_of(&s).vias.len() > 4, "{}", board_of(&s).vias.len());
        let (mut moved, mut stopped, mut refused, mut slowest) = (0, 0, 0, 0.0_f64);
        for i in 0..count {
            // From the routed board, or from what the drags before have left.
            if i % 6 == 0 {
                s.session = first.clone();
            }
            let was = errors(&mut s);
            let b = board_of(&s).clone();
            let by = Pt::new(
                (dice(&mut n) % 81) as i64 * 100_000 - 4_000_000,
                (dice(&mut n) % 81) as i64 * 100_000 - 4_000_000,
            );
            // Without pushing a track goes where it is put.
            let q = if !push || i % 3 > 0 {
                let id = *b
                    .vias
                    .keys()
                    .nth(dice(&mut n) as usize % b.vias.len())
                    .unwrap();
                board::slide_via(&b, id, by)
            } else {
                let k = dice(&mut n) as usize % b.tracks.len();
                let (id, t) = b.tracks.iter().nth(k).unwrap();
                let Seg::Line { a, b: z } = t.seg else {
                    continue;
                };
                let mid = a + Pt::new((z - a).x.0 / 2, (z - a).y.0 / 2);
                board::slide_pair(&b, *id, mid, by, &[])
            };
            let Some(q) = q else { continue };
            s.notice = None;
            let depth = s.session.undo_depth();
            let clock = std::time::Instant::now();
            slide(&mut s, q);
            slowest = slowest.max(clock.elapsed().as_secs_f64());
            let steps = s.session.undo_depth() - depth;
            assert!(steps <= 1);
            let said = s.notice.clone().unwrap_or_default();
            moved += steps;
            stopped += usize::from(said.starts_with("The via stopped"));
            refused += usize::from(steps == 0);
            assert!(steps == 1 || !said.is_empty(), "refused without a word");
            for (code, now) in errors(&mut s) {
                let before = was.get(&code).copied().unwrap_or(0);
                assert!(
                    now <= before,
                    "drag {i}, push {push}: {now} {code}, {before} before; {said}"
                );
            }
        }
        println!(
            "push {push}: {moved} moved, {stopped} of them stopped early, {refused} refused; slowest {:.0} ms",
            slowest * 1e3
        );
        assert!(moved > count / 3 && stopped > 0);
    }
}
