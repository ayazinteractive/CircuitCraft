//! Better ways for routing that is already there: fewer vias, shorter, at 45 degrees; never the other way round.
use super::interactive::length;
use super::*;

/// The unlocked copper of a net, if the router would lay the same kind: plain lines in the usual width, vias of the
/// usual size through the whole board.
struct Own {
    tracks: Vec<(TrackId, Track)>,
    vias: Vec<(ViaId, Via)>,
}
impl Own {
    fn copper(&self) -> Copper {
        let tracks = self.tracks.iter().map(|t| t.1.clone());
        (
            tracks.collect(),
            self.vias.iter().map(|v| v.1.clone()).collect(),
        )
    }
}
fn own(b: &Board, n: &NetName, cu: &[LayerId], drc: &Drc) -> Option<Own> {
    let mine = |o: &Option<NetName>| o.as_ref() == Some(n);
    let tracks = b.tracks.iter().filter(|t| mine(&t.1.net) && !t.1.locked);
    let vias = b.vias.iter().filter(|v| mine(&v.1.net) && !v.1.locked);
    let own = Own {
        tracks: tracks.map(|(k, t)| (*k, t.clone())).collect(),
        vias: vias.map(|(k, v)| (*k, v.clone())).collect(),
    };
    let plain = own.tracks.iter().all(|(_, t)| match t.seg {
        Seg::Line { a, b } => {
            let mid = Pt::new((a.x + b.x).0 / 2, (a.y + b.y).0 / 2);
            t.width <= width(&drc.limits_for(Some(n), t.layer, mid)) && cu.contains(&t.layer)
        }
        Seg::Arc { .. } => false,
    });
    let usual = own.vias.iter().all(|(_, v)| {
        let l = drc.limits_for(Some(n), F_CU, v.at);
        let ring = l.annular.unwrap_or_default();
        let ends = Some(&v.from.min(v.to)) == cu.first() && Some(&v.from.max(v.to)) == cu.last();
        let same = |r: (Nm, Nm)| (v.size, v.drill) == (r.0.max(r.1 + ring + ring), r.1);
        ends && l.via.is_some_and(same) && v.finish.is_default()
    });
    (plain && usual && !own.tracks.is_empty()).then_some(own)
}

type Copper = (Vec<Track>, Vec<Via>);
type Gone = (Vec<TrackId>, Vec<ViaId>);
/// What the new ways replace, and their copper.
fn change(todo: &[(&NetName, Own)], new: &[Option<Copper>]) -> (Gone, Vec<Track>, Vec<Via>) {
    let mut out: (Gone, Vec<Track>, Vec<Via>) = Default::default();
    for ((_, o), n) in todo.iter().zip(new) {
        let Some((tracks, vias)) = n else { continue };
        out.0.0.extend(o.tracks.iter().map(|t| t.0));
        out.0.1.extend(o.vias.iter().map(|v| v.0));
        out.1.extend(tracks.iter().cloned());
        out.2.extend(vias.iter().cloned());
    }
    out
}
fn net_of<'a>(p: &'a Project, i: &'a Item) -> Option<&'a NetName> {
    let b = p.board.as_ref()?;
    match i {
        Item::Track(t) => b.tracks.get(t)?.net.as_ref(),
        Item::Via(v) => b.vias.get(v)?.net.as_ref(),
        Item::Net(n) => Some(n),
        _ => None,
    }
}

/// The nets with copper that may be laid again, how many must stay, and the board without that copper.
fn movable<'a>(
    p: &Project,
    board: &Board,
    nets: BTreeSet<&'a NetName>,
    area: &[Pt],
) -> (Vec<(&'a NetName, Own)>, usize, Project) {
    let (cu, drc) = (copper_layers(board), Drc::new(p));
    let mut pins: BTreeMap<NetName, Vec<Pt>> = BTreeMap::new();
    for f in board.footprints.values() {
        for pad in &f.footprint.pads {
            if let Some(n) = f.nets.get(&pad.number) {
                let at = place(pad.at, f.at, f.rot, f.back);
                pins.entry(n.clone()).or_default().push(at);
            }
        }
    }
    let pairs: Vec<_> = pairs::find(p, &pins);
    let inside = |at: Pt| area.is_empty() || in_ring(at, area);
    let mut kept = 0;
    let todo: Vec<(&'a NetName, Own)> = (nets.into_iter())
        .filter(|n| pins.get(*n).is_some_and(|v| v.iter().all(|p| inside(*p))))
        .filter(|n| board.tracks.values().any(|t| t.net.as_ref() == Some(n)))
        .filter_map(|n| {
            let bound = pairs.iter().any(|x| x.0 == *n || x.1 == *n)
                || drc
                    .limits_for(Some(n), F_CU, Pt::default())
                    .length
                    .is_some();
            let own = own(board, n, &cu, &drc).filter(|_| !bound);
            kept += usize::from(own.is_none());
            Some((n, own?))
        })
        .collect();
    let mut bare = p.clone();
    if let Some(b) = &mut bare.board {
        for (_, o) in &todo {
            o.tracks.iter().for_each(|t| drop(b.tracks.remove(&t.0)));
            o.vias.iter().for_each(|v| drop(b.vias.remove(&v.0)));
        }
    }
    (todo, kept, bare)
}
/// Where nets stayed open: takes up the routing that may move and lays everything again. `res` stays if that does
/// not close more.
pub(super) fn again(p: &Project, r: &RouteRequest, res: RouteResult, c: &Cancel) -> RouteResult {
    let Some(board) = &p.board else { return res };
    let everything = RouteRequest::default();
    let all: BTreeSet<&NetName> = scope(p, &everything).collect();
    let (todo, _, bare) = movable(p, board, all, &r.area);
    let mut nets: Vec<NetName> = scope(p, r).cloned().collect();
    nets.extend(todo.iter().map(|t| t.0.clone()));
    let wider = RouteRequest {
        scope: RouteScope::Nets(nets),
        ..r.clone()
    };
    let mut next = finish(&bare, &wider, &mut |_| {}, c);
    if !c.is_cancelled() && next.open.len() >= res.open.len() {
        return res;
    }
    let own = || todo.iter().map(|t| &t.1);
    next.removed.0 = own().flat_map(|o| o.tracks.iter().map(|t| t.0)).collect();
    next.removed.1 = own().flat_map(|o| o.vias.iter().map(|v| v.0)).collect();
    let m = format!("{} nets were laid again to make room", todo.len());
    next.messages.push(m);
    next
}

pub(super) fn improve(
    p: &Project,
    r: &RouteRequest,
    progress: &mut dyn FnMut(f32),
    c: &Cancel,
) -> RouteResult {
    let mut res = RouteResult::default();
    let Some(board) = &p.board else { return res };
    let (cu, drc) = (copper_layers(board), Drc::new(p));
    if let RouteScope::Nets(want) = &r.scope {
        let known: BTreeSet<&NetName> = scope(p, r).collect();
        let unknown = want.iter().filter(|n| !known.contains(n));
        let why = "no pad on the board is connected to this net";
        res.failed.extend(unknown.map(|n| (n.clone(), why.into())));
    }
    let nets: BTreeSet<&NetName> = scope(p, r).collect();
    let (todo, kept, bare) = movable(p, board, nets, &r.area);
    if kept > 0 {
        res.messages.push(format!(
            "{kept} nets stay as they are: pairs, tuned lengths, arcs, locked tracks, or widths and vias of their own"
        ));
    }
    let Some(b) = bare.board.as_ref().filter(|_| !todo.is_empty()) else {
        return res;
    };
    let order: Vec<&NetName> = todo.iter().map(|t| t.0).collect();
    let g = match pick_grid(&bare, b, &cu, &CELLS, &drc, &order, c) {
        Ok(g) => g,
        Err(e) => {
            res.messages.push(e);
            return res;
        }
    };
    let (base, poured) = (board_shapes(b, &cu), fills(b, &cu, &drc));
    let costs = (r.via_cost.max(1) * 14 / 10, r.via_in_pad);
    let mut router = auto::Router::new(&bare, &g, &drc, (&base, &poured), &order, costs, c);
    router.improve(todo.iter().map(|t| t.1.copper()).collect(), &mut |v| {
        progress(v * 0.95)
    });
    let mut new: Vec<Option<Copper>> = (router.nets.iter().zip(&todo))
        .map(|(n, old)| {
            let w = n.wire.as_ref()?;
            let now = (w.tracks().cloned().collect(), w.vias().cloned().collect());
            (now != old.1.copper()).then_some(now)
        })
        .collect();
    // A net that cuts a pour in two on its new way goes back.
    let none = Default::default();
    let open = |new: &[Option<Copper>]| {
        let (gone, tracks, vias) = change(&todo, new);
        count_open(p, &gone, (&tracks, &vias), c)
    };
    let before = count_open(p, &none, (&[], &[]), c);
    let mut now = open(&new);
    for k in 0..new.len() {
        if now <= before || c.is_cancelled() {
            break;
        }
        let Some(one) = new[k].take() else { continue };
        let less = open(&new);
        if less < now {
            now = less;
        } else {
            new[k] = Some(one);
        }
    }
    let stopped = || RouteResult {
        messages: vec!["cancelled".into()],
        ..Default::default()
    };
    // DRC has the last word: a net with a new finding keeps its old tracks.
    let key = |f: &Finding| (f.code.clone(), f.message.clone(), f.at);
    let check = |p: &Project| {
        let mut p = p.clone();
        for z in p.board.iter_mut().flat_map(|b| b.zones.values_mut()) {
            z.filled_at = None;
        }
        Drc::new(&p).check(c)
    };
    let old: BTreeSet<_> = check(p).iter().map(key).collect();
    loop {
        if c.is_cancelled() {
            return stopped();
        }
        (res.removed, res.tracks, res.vias) = change(&todo, &new);
        let mut trial = p.clone();
        let edit = interactive::Edit {
            remove: res.removed.0.clone(),
            tracks: res.tracks.clone(),
            vias: res.vias.clone(),
            ..Default::default()
        };
        if let Some(b) = &mut trial.board {
            res.removed.1.iter().for_each(|v| drop(b.vias.remove(v)));
        }
        pairs::put(&mut trial, edit);
        let mut bad = check(&trial);
        bad.retain(|f| !old.contains(&key(f)));
        if c.is_cancelled() {
            return stopped();
        }
        let guilty: BTreeSet<&NetName> = bad
            .iter()
            .flat_map(|f| f.subjects.iter().filter_map(|i| net_of(&trial, i)))
            .collect();
        let mut back = false;
        for ((n, _), now) in todo.iter().zip(&mut new) {
            back |= guilty.contains(n) && now.take().is_some();
        }
        if !back {
            if !bad.is_empty() {
                new.iter_mut().for_each(|n| *n = None);
                continue;
            }
            break;
        }
    }
    let after = count_open(p, &res.removed, (&res.tracks, &res.vias), c);
    if c.is_cancelled() {
        return stopped();
    }
    if after > before {
        return RouteResult {
            messages: vec!["No better way was found that keeps the pours whole".into()],
            ..Default::default()
        };
    }
    let long =
        |t: &mut dyn Iterator<Item = &Track>| t.fold(0.0, |sum, t| sum + length(&t.seg)) / 1e6;
    let gone = res.removed.0.iter().filter_map(|t| board.tracks.get(t));
    res.messages.push(format!(
        "{} of {} nets have a better way: {} instead of {} vias, {:.1} instead of {:.1} mm of track",
        new.iter().flatten().count(),
        todo.len(),
        res.vias.len(),
        res.removed.1.len(),
        long(&mut res.tracks.iter()),
        long(&mut gone.into_iter()),
    ));
    progress(1.0);
    res
}
