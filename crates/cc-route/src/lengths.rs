//! Nets with a length range: after routing, those that are too short get meanders.
use super::interactive::{Edit, net_length, strip, tune_until};
use super::*;

/// How far inside the range a tuned net ends.
const MARGIN: i64 = 50_000;

/// Brings the new tracks into the ranges of their nets as far as there is room, and reports the rest.
pub(super) fn tune_all(p: &Project, res: &mut RouteResult, c: &Cancel) {
    let drc = Drc::new(p);
    let paired = |n: &NetName| {
        p.rules.values().find_map(|r| match &r.scope {
            Scope::Pair(a, b) if a == n || b == n => r.limits.length.map(|l| (l, Some((a, b)))),
            _ => None,
        })
    };
    let open: BTreeSet<&NetName> = res.open.iter().map(|o| &o.net).collect();
    let nets: BTreeSet<NetName> = res.tracks.iter().filter_map(|t| t.net.clone()).collect();
    type Range<'a> = (NetName, (Nm, Nm), Option<(&'a NetName, &'a NetName)>);
    let todo: Vec<Range> = (nets.into_iter().filter(|n| !open.contains(n)))
        .filter_map(|n| {
            let own = || drc.limits_for(Some(&n), F_CU, Pt::default()).length;
            let (range, pair) = paired(&n).or_else(|| Some((own()?, None)))?;
            Some((n, range, pair))
        })
        .collect();
    if todo.is_empty() {
        return;
    }
    // Only the new tracks may move.
    let mut work = p.clone();
    if let Some(b) = &mut work.board {
        b.tracks.values_mut().for_each(|t| t.locked = true);
    }
    let new = Edit {
        tracks: res.tracks.clone(),
        vias: res.vias.clone(),
        ..Default::default()
    };
    pairs::put(&mut work, new);
    let Ok(mut work) = strip(&work) else { return };
    let long = |p: &Project, n: &NetName| p.board.as_ref().map_or(Nm(0), |b| net_length(b, n));
    // The one that needs the most room goes first.
    let mut todo: Vec<(i64, Range)> = (todo.into_iter())
        .map(|t| (t.1.0.0 - long(&work, &t.0).0, t))
        .collect();
    todo.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.0.cmp(&b.1.0)));
    let mut tuned: Vec<(NetName, String)> = Vec::new();
    for (_, (n, (min, max), pair)) in todo {
        if c.is_cancelled() {
            return;
        }
        let now = long(&work, &n);
        let range = format!("{} - {} mm", min.to_mm(), max.to_mm());
        let is = format!("{} is {:.3} mm long, allowed {range}", n.0, now.to_mm());
        if now > max {
            let over = (now - max).to_mm();
            res.messages.push(format!(
                "{is}: {over:.3} mm too long. Its way is not shorter here; move the parts closer or allow more"
            ));
            continue;
        }
        if now >= min {
            continue;
        }
        let target = min + Nm(MARGIN.min((max - min).0 / 2));
        let mut next = work.clone();
        let done = tune_until(&work, &n, target, c).and_then(|e| {
            pairs::put(&mut next, e);
            let Some((a, b)) = pair else { return Ok(()) };
            // The meander must not come beside the partner at another gap.
            let bad = |p: &Project| {
                let found = Drc::new(p).check(c).into_iter();
                let found = found.filter(|f| pairs::RULES[..2].contains(&f.code.as_str()));
                found
                    .filter(|f| f.message.contains(&a.0) && f.message.contains(&b.0))
                    .count()
            };
            if bad(&next) > bad(&work) {
                return Err("a meander would break the gap of the pair".into());
            }
            Ok(())
        });
        match done {
            Ok(()) => {
                work = next;
                tuned.push((n, is));
            }
            Err(e) => res.messages.push(format!(
                "{is}: {:.3} mm too short. {e}",
                (min - now).to_mm()
            )),
        }
    }
    let on = |t: &Track| tuned.iter().any(|n| t.net.as_ref() == Some(&n.0));
    let mut tracks: Vec<Track> = res.tracks.iter().filter(|t| !on(t)).cloned().collect();
    let made = work.board.into_iter().flat_map(|b| b.tracks.into_values());
    tracks.extend(made.filter(|t| !t.locked && on(t)));
    // A meander can cut a pour in two.
    let count = |t: &[Track]| count_open(p, &Default::default(), (t, &res.vias), c);
    let pours = p.board.iter().any(|b| !b.zones.is_empty());
    if !tuned.is_empty() && pours && count(&tracks) > count(&res.tracks) {
        let why = |t: (NetName, String)| format!("{}: a meander would cut a pour in two", t.1);
        res.messages.extend(tuned.into_iter().map(why));
        return;
    }
    res.tracks = tracks;
}
