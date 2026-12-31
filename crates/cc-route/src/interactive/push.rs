//! Shove router. A colliding track or via yields to what is already settled ("frozen") and to what can
//! never move; the copper it runs into then yields in turn. `cc-drc` alone decides what collides.
use super::walk::{MARGIN, Way, along, around, exits, grow, is_45, simplify, union};
use super::*;
use crate::{flatten, outline_edges};
use cc_drc::art;
use cc_geom::{dist_pt_seg, in_ring, place};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Longest chain of items that push each other.
const MAX_DEPTH: u32 = 24;
/// Detours tried in one call: keeps the hand tool fluent when there is no solution.
const MAX_WORK: u32 = 150;
/// How an item can yield, in the order it is tried. Moving a via or a joint comes last.
const STAGES: [Option<Way>; 4] = [
    Some(Way::Shortest),
    Some(Way::Forward),
    Some(Way::Backward),
    None,
];

pub fn push(
    p: &Project,
    net: Option<&NetName>,
    layer: LayerId,
    path: &[Pt],
    width: Nm,
) -> Result<Edit, String> {
    let bare = strip(p)?;
    let line = simplify(path);
    if line.len() < 2 {
        return Err("The path needs at least two different points".into());
    }
    let seg = Seg::Line {
        a: line[0],
        b: line[1],
    };
    let head = Track {
        net: net.cloned(),
        layer,
        width,
        seg,
        locked: false,
    };
    let mut next = bare.clone();
    let ids = insert(&mut next, lines(&head, &line));
    let mut shove = Shove {
        frozen: ids.clone(),
        work: Cell::new(MAX_WORK),
    };
    let s = State::new(next);
    for id in &ids {
        if let Some(f) = s.hits(id).iter().find(|f| shove.blocks(&s, f)) {
            return Err(format!("Blocked by {}", s.name(f.subjects.first())));
        }
    }
    let s = shove.clear(s, &ids, MAX_DEPTH)?;

    let (Some(old), Some(new)) = (&bare.board, &s.p.board) else {
        return Err("The project has no board".into());
    };
    let gone = old.tracks.iter().filter(|t| !new.tracks.contains_key(t.0));
    let mut gone: Vec<(TrackId, &Track)> = gone.map(|(id, t)| (*id, t)).collect();
    let mut tracks = lines(&head, &line);
    for (id, t) in &new.tracks {
        if old.tracks.contains_key(id) || ids.contains(&Item::Track(*id)) {
            continue;
        }
        // A piece that ended up where it was is not a change.
        match gone.iter().position(|g| g.1 == t) {
            Some(i) => drop(gone.remove(i)),
            None => tracks.push(t.clone()),
        }
    }
    let moved = new.vias.iter().filter(|(id, v)| {
        let was = old.vias.get(id);
        was.is_some_and(|o| o.at != v.at)
    });
    let edit = Edit {
        remove: gone.into_iter().map(|g| g.0).collect(),
        tracks,
        vias: vec![],
        move_vias: moved.map(|(id, v)| (*id, v.at)).collect(),
    };
    accept(&bare, edit)
}

fn insert(p: &mut Project, tracks: Vec<Track>) -> Vec<Item> {
    let Some(b) = &mut p.board else { return vec![] };
    let add = |t| {
        let id = TrackId::new();
        b.tracks.insert(id, t);
        Item::Track(id)
    };
    tracks.into_iter().map(add).collect()
}
fn ends(t: &Track) -> (Pt, Pt) {
    match t.seg {
        Seg::Line { a, b } | Seg::Arc { a, b, .. } => (a, b),
    }
}
/// The track as a line that starts at p. Arcs become at most 32 chords.
fn line_from(t: &Track, p: Pt) -> Vec<Pt> {
    let all = flatten(&t.seg);
    let step = all.len().div_ceil(32).max(1);
    let mut out: Vec<Pt> = all.iter().copied().step_by(step).collect();
    if out.last() != all.last() {
        out.extend(all.last());
    }
    if ends(t).0 != p {
        out.reverse();
    }
    out
}
fn point(like: &Track, at: Pt) -> Track {
    Track {
        seg: Seg::Line { a: at, b: at },
        ..like.clone()
    }
}

/// A board with its rule checker.
#[derive(Clone)]
struct State {
    p: Project,
    drc: Rc<Drc>,
}
impl State {
    fn new(p: Project) -> Self {
        let drc = Rc::new(Drc::new(&p));
        State { p, drc }
    }
    fn track(&self, id: &TrackId) -> Option<&Track> {
        self.p.board.as_ref()?.tracks.get(id)
    }
    fn via(&self, id: &ViaId) -> Option<&Via> {
        self.p.board.as_ref()?.vias.get(id)
    }
    fn has(&self, i: &Item) -> bool {
        match i {
            Item::Track(id) => self.track(id).is_some(),
            Item::Via(id) => self.via(id).is_some(),
            _ => false,
        }
    }
    fn hits(&self, i: &Item) -> Vec<Finding> {
        match i {
            Item::Track(id) => (self.track(id)).map(|t| hits(&self.drc, Copper::Track(t))),
            Item::Via(id) => self.via(id).map(|v| hits(&self.drc, Copper::Via(v))),
            _ => None,
        }
        .unwrap_or_default()
    }
    fn name(&self, i: Option<&Item>) -> String {
        let of = |n: &Option<NetName>| n.as_ref().map_or("no net".into(), |n| n.0.clone());
        let lock = |l: bool| if l { "locked " } else { "" };
        match i {
            None => "the board edge".into(),
            Some(Item::Zone(_)) => "a keepout zone".into(),
            Some(Item::Pad(f, n)) => {
                let b = self.p.board.as_ref();
                let f = b.and_then(|b| b.footprints.get(f));
                format!("pad {n} of {}", f.map_or("?", |f| f.designator.as_str()))
            }
            Some(Item::Track(id)) => self.track(id).map_or("a track".into(), |t| {
                format!("a {}track of {}", lock(t.locked), of(&t.net))
            }),
            Some(Item::Via(id)) => self.via(id).map_or("a via".into(), |v| {
                format!("a {}via of {}", lock(v.locked), of(&v.net))
            }),
            Some(Item::BoardShape(_) | Item::Footprint(_)) => "a drawing on copper".into(),
            Some(_) => "another item".into(),
        }
    }
    /// The item grown by `r`, as polygons.
    fn region(&self, i: Option<&Item>, r: f64) -> Vec<Poly> {
        let Some(b) = &self.p.board else {
            return vec![];
        };
        match i {
            None => (outline_edges(b).iter())
                .flat_map(|e| grow(&[e.0, e.1], false, r))
                .collect(),
            Some(Item::Zone(id)) => (b.zones.get(id)).map_or(vec![], |z| grow(&z.outline, true, r)),
            Some(Item::Via(id)) => {
                (b.vias.get(id)).map_or(vec![], |v| grow(&[v.at], false, r + v.size.0 as f64 / 2.0))
            }
            Some(Item::Track(id)) => b.tracks.get(id).map_or(vec![], |t| {
                let (all, line) = (flatten(&t.seg), line_from(t, ends(t).0));
                let bulge = |p: &Pt| {
                    let to = line.windows(2).map(|w| dist_pt_seg(*p, w[0], w[1]));
                    to.fold(f64::MAX, f64::min)
                };
                let bulge = match t.seg {
                    Seg::Line { .. } => 0.0,
                    Seg::Arc { .. } => all.iter().map(bulge).fold(0.0, f64::max),
                };
                grow(&line, false, r + bulge + t.width.0 as f64 / 2.0)
            }),
            Some(Item::Pad(id, number)) => {
                let f = b.footprints.get(id);
                let pads = f.iter().flat_map(|f| f.footprint.pads.iter());
                let mine = pads.filter(|p| p.number == *number);
                mine.flat_map(|p| f.map_or(vec![], |f| pad_region(f, p, r)))
                    .collect()
            }
            Some(i @ (Item::BoardShape(_) | Item::Footprint(_))) => (art(b).iter())
                .filter(|a| a.item == *i)
                .flat_map(|a| grow(&a.pts, a.closed, r + a.r))
                .collect(),
            Some(_) => vec![],
        }
    }
    /// What lies under this thin probe, on any net. The probe's own net name cannot exist.
    fn under(&self, c: Copper) -> Vec<Item> {
        let found = hits(&self.drc, c).into_iter().filter(|f| f.code == "short");
        found.flat_map(|f| f.subjects).collect()
    }
    fn pad_net(&self, f: &FootprintId, number: &str) -> Option<&NetName> {
        let b = self.p.board.as_ref()?;
        b.footprints.get(f)?.nets.get(number)
    }
}
fn probe_net() -> Option<NetName> {
    Some(NetName("\0probe".into()))
}
fn pad_region(f: &Placed, p: &Pad, r: f64) -> Vec<Poly> {
    let (hx, hy) = (p.size.x.0 / 2, p.size.y.0 / 2);
    let (pts, closed, own) = match &p.shape {
        PadShape::Round | PadShape::Oval => {
            let m = hx.min(hy);
            let e = Pt::new(hx - m, hy - m);
            (vec![Pt::default() - e, e], false, m as f64 + 1.0)
        }
        PadShape::Polygon(v) if !v.is_empty() => (v.clone(), true, 0.0),
        _ => {
            let c = [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)];
            (c.map(|(x, y)| Pt::new(x, y)).to_vec(), true, 0.0)
        }
    };
    let world = |q| place(place(q, p.at, p.rot, false), f.at, f.rot, f.back);
    let pts: Vec<Pt> = pts.into_iter().map(world).collect();
    grow(&pts, closed, r + own)
}

/// Obstacles found so far, with the distance the moving item must keep from each.
#[derive(Default)]
struct Obstacles(BTreeMap<Option<Item>, f64>);
impl Obstacles {
    /// Returns false when the finding says nothing new.
    fn add(&mut self, f: &Finding, r: f64) -> bool {
        let e = self.0.entry(f.subjects.first().cloned()).or_insert(-1.0);
        let grew = r > *e;
        *e = e.max(r);
        grew
    }
    fn area(&self, s: &State) -> Vec<Poly> {
        let parts = self.0.iter();
        let parts: Vec<Poly> = parts
            .flat_map(|(i, r)| s.region(i.as_ref(), r + MARGIN))
            .collect();
        union(&parts)
    }
    /// What stands in the way: something that never moves if there is one.
    fn blame(&self, shove: &Shove, s: &State) -> String {
        let fixed = |i: &&Option<Item>| i.as_ref().is_none_or(|i| !shove.frozen.contains(i));
        let mut all = self.0.keys();
        let worst = self.0.keys().find(fixed).or_else(|| all.next());
        worst.map_or("other copper".into(), |i| s.name(i.as_ref()))
    }
}

/// One way to yield: the changed board and what must be checked next, group by group.
type Change = (Project, Vec<Vec<Item>>);
struct Shove {
    /// Settled for now: the new track and everything it has pushed on the way to the current item.
    frozen: Vec<Item>,
    work: Cell<u32>,
}
impl Shove {
    /// Takes one unit of effort; false when it is used up.
    fn spend(&self) -> bool {
        let left = self.work.get();
        self.work.set(left.saturating_sub(1));
        left > 0
    }
    fn blocks(&self, s: &State, f: &Finding) -> bool {
        match f.subjects.first() {
            Some(i @ Item::Track(id)) => {
                self.frozen.contains(i) || s.track(id).is_some_and(|t| t.locked)
            }
            Some(i @ Item::Via(id)) => {
                self.frozen.contains(i) || s.via(id).is_some_and(|v| v.locked)
            }
            _ => true,
        }
    }
    /// Makes everything that touches `items` yield.
    fn clear(&mut self, mut s: State, items: &[Item], depth: u32) -> Result<State, String> {
        for i in items {
            while let Some(f) = s.hits(i).into_iter().find(|f| !self.blocks(&s, f)) {
                let Some(other) = f.subjects.first() else {
                    break;
                };
                s = self.give_way(s, other, depth)?;
            }
        }
        Ok(s)
    }
    /// Checks a group that has just been moved: it yields again or pushes on.
    fn settle(&mut self, s: State, group: &[Item], depth: u32) -> Result<State, String> {
        let live = |s: &State, me: &Self| -> Vec<Item> {
            let mut g = group.to_vec();
            g.retain(|i| s.has(i) && !me.frozen.contains(i));
            g
        };
        let mut s = s;
        let mut now = live(&s, self);
        while let Some(i) = (now.iter())
            .find(|i| s.hits(i).iter().any(|f| self.blocks(&s, f)))
            .cloned()
        {
            s = self.give_way(s, &i, depth)?;
            // A via keeps its id, so it is done once it is clear; tracks get new ids.
            now = live(&s, self);
        }
        let mark = self.frozen.len();
        self.frozen.extend(now.iter().cloned());
        let out = self.clear(s, &now, depth);
        self.frozen.truncate(mark);
        out
    }
    fn give_way(&mut self, s: State, i: &Item, depth: u32) -> Result<State, String> {
        let (mut first, mut tried) = (None, Vec::new());
        for way in STAGES {
            let options = match self.options(&s, i, way, &mut tried) {
                Ok(o) => o,
                // A held joint is the real reason; the line around it only failed because of that.
                Err(e) if way.is_none() => {
                    first = Some(e);
                    continue;
                }
                Err(e) => {
                    first.get_or_insert(e);
                    continue;
                }
            };
            for (p, groups) in options {
                if depth == 0 || !self.spend() {
                    let e = format!("Too crowded: no room to move {}", s.name(Some(i)));
                    return Err(first.unwrap_or(e));
                }
                let mut next = Ok(State::new(p));
                for g in &groups {
                    next = next.and_then(|s| self.settle(s, g, depth - 1));
                }
                match next {
                    Ok(s) => return Ok(s),
                    Err(e) => drop(first.get_or_insert(e)),
                }
            }
        }
        Err(first.unwrap_or_else(|| format!("No room to move {}", s.name(Some(i)))))
    }
    fn options(
        &self,
        s: &State,
        i: &Item,
        way: Option<Way>,
        tried: &mut Vec<Vec<Pt>>,
    ) -> Result<Vec<Change>, String> {
        let id = match i {
            Item::Track(id) => id,
            Item::Via(id) if way.is_none() => {
                let v = s.via(id).ok_or("Item is gone")?;
                return self.move_joint(s, v.at, v.from, &v.net);
            }
            _ => return Ok(vec![]),
        };
        let t = s.track(id).ok_or("Item is gone")?.clone();
        if let Some(o) = self.split(s, *id, &t) {
            return Ok(if way == STAGES[0] { vec![o] } else { vec![] });
        }
        let (ids, line) = self.chain(s, *id, &t);
        let Some(way) = way else {
            let mut out = Vec::new();
            let mut held = None;
            for p in [line[0], line[line.len() - 1]] {
                match self.move_joint(s, p, t.layer, &t.net) {
                    Ok(o) => out.extend(o),
                    Err(e) => held = Some(e),
                }
            }
            return held.filter(|_| out.is_empty()).map_or(Ok(out), Err);
        };
        let line = self.avoid(s, &line, &t, way)?;
        if tried.contains(&line) {
            return Ok(vec![]);
        }
        let mut p = s.p.clone();
        if let Some(b) = &mut p.board {
            b.tracks.retain(|k, _| !ids.contains(k));
        }
        let new = insert(&mut p, lines(&t, &line));
        tried.push(line);
        Ok(vec![(p, vec![new])])
    }
    /// The line led around everything that blocks it.
    fn avoid(&self, s: &State, line: &[Pt], t: &Track, way: Way) -> Result<Vec<Pt>, String> {
        let (mut cand, mut obst) = (line.to_vec(), Obstacles::default());
        while self.spend() {
            let (mut bad, mut grew) = (false, false);
            for piece in lines(t, &cand) {
                for f in hits(&s.drc, Copper::Track(&piece)) {
                    if self.blocks(s, &f) {
                        bad = true;
                        grew |= obst.add(&f, self.keep(s, &t.net, &f) + t.width.0 as f64 / 2.0);
                    }
                }
            }
            if !bad {
                return Ok(cand);
            }
            let next = around(line, &obst.area(s), way).filter(|_| grew);
            let Some(next) = next else { break };
            cand = next;
        }
        let (net, by) = (name_net(&t.net), obst.blame(self, s));
        Err(format!("No room to move {net}: blocked by {by}"))
    }
    /// Clearance to the subject of the finding.
    fn keep(&self, s: &State, net: &Option<NetName>, f: &Finding) -> f64 {
        let at = f.at.unwrap_or_default();
        let other = match f.subjects.first() {
            Some(Item::Zone(_)) => return 0.0,
            Some(Item::Track(id)) => s.track(id).and_then(|t| t.net.as_ref()),
            Some(Item::Via(id)) => s.via(id).and_then(|v| v.net.as_ref()),
            Some(Item::Pad(id, n)) => s.pad_net(id, n),
            _ => None,
        };
        s.drc.need(net.as_ref(), other, at).0 as f64
    }

    /// Cuts the track where other copper of its net joins it halfway, so that every joint is an end.
    fn split(&self, s: &State, id: TrackId, t: &Track) -> Option<Change> {
        let b = s.p.board.as_ref()?;
        let Seg::Line { a, b: z } = t.seg else {
            return None;
        };
        let inner = |p: Pt, (a, b): (Pt, Pt)| {
            dist_pt_seg(p, a, b) <= 2.0 && dist(p, a) > 2.0 && dist(p, b) > 2.0
        };
        let near = |u: &Track| u.net == t.net && u.layer == t.layer;
        let mut cuts: Vec<Pt> = (b.tracks.values().filter(|u| near(u)))
            .flat_map(|u| <[Pt; 2]>::from(ends(u)))
            .filter(|p| inner(*p, (a, z)))
            .collect();
        let probe = Track {
            net: probe_net(),
            width: Nm(1),
            ..t.clone()
        };
        for i in s.under(Copper::Track(&probe)) {
            let centers = match &i {
                Item::Via(v) => {
                    let v = s.via(v).filter(|v| v.net == t.net);
                    v.iter().map(|v| v.at).collect()
                }
                Item::Pad(f, n) if s.pad_net(f, n) == t.net.as_ref() => {
                    let f = b.footprints.get(f);
                    let pads = f
                        .iter()
                        .flat_map(|f| f.footprint.pads.iter().map(move |p| (f, p)));
                    pads.filter(|(_, p)| p.number == *n)
                        .map(|(f, p)| place(p.at, f.at, f.rot, f.back))
                        .collect()
                }
                _ => vec![],
            };
            for c in centers {
                let l = dist(a, z);
                let (dx, dy) = ((z.x.0 - a.x.0) as f64 / l, (z.y.0 - a.y.0) as f64 / l);
                let along_t = (c.x.0 - a.x.0) as f64 * dx + (c.y.0 - a.y.0) as f64 * dy;
                let foot = along(a, z, along_t.clamp(0.0, l), 0.0);
                // The exact centre keeps a via movable.
                let foot = if dist(foot, c) <= 2.0 { c } else { foot };
                let on = s.under(Copper::Track(&point(&probe, foot)));
                if inner(foot, (a, z)) && on.contains(&i) {
                    cuts.push(foot);
                }
            }
        }
        cuts.sort_by(|p, q| dist(a, *p).total_cmp(&dist(a, *q)));
        cuts.dedup();
        let crossed: Vec<(TrackId, Pt)> = (b.tracks.iter())
            .filter(|(k, u)| near(u) && !u.locked && !self.frozen.contains(&Item::Track(**k)))
            .filter(|(k, u)| **k != id && matches!(u.seg, Seg::Line { .. }))
            .filter_map(|(k, u)| Some((*k, [a, z].into_iter().find(|p| inner(*p, ends(u)))?)))
            .collect();
        if cuts.is_empty() && crossed.is_empty() {
            return None;
        }
        let mut p = s.p.clone();
        let mut groups = Vec::new();
        let mine = (id, [vec![a], cuts, vec![z]].concat());
        let theirs = crossed.into_iter().filter_map(|(k, at)| {
            let (a, b) = ends(b.tracks.get(&k)?);
            Some((k, vec![a, at, b]))
        });
        for (k, pts) in std::iter::once(mine).chain(theirs) {
            if let Some(old) = p.board.as_mut().and_then(|b| b.tracks.remove(&k)) {
                let new = insert(&mut p, lines(&old, &pts));
                groups.extend(new.into_iter().map(|i| vec![i]));
            }
        }
        Some((p, groups))
    }
    /// The track and its neighbours up to the next pad, via or branch.
    fn chain(&self, s: &State, id: TrackId, t: &Track) -> (Vec<TrackId>, Vec<Pt>) {
        let (mut ids, mut line) = (vec![id], line_from(t, ends(t).0));
        for _ in 0..2 {
            line.reverse();
            while let Some(&p) = line.last() {
                let here = self.at_joint(s, p, t.layer, &t.net);
                let [(x, _), (y, _)] = here.tracks[..] else {
                    break;
                };
                let next = if ids.contains(&x) { y } else { x };
                if here.held.is_some() || !here.vias.is_empty() || ids.contains(&next) {
                    break;
                }
                let Some(u) = s.track(&next).filter(|u| u.width == t.width) else {
                    break;
                };
                if !matches!(u.seg, Seg::Line { .. }) {
                    break;
                }
                ids.push(next);
                line.extend(&line_from(u, p)[1..]);
            }
        }
        (ids, line)
    }
    /// Copper of the net that meets at p.
    fn at_joint(&self, s: &State, p: Pt, layer: LayerId, net: &Option<NetName>) -> Joint {
        let mut j = Joint::default();
        let Some(b) = &s.p.board else { return j };
        for (id, v) in b.vias.iter().filter(|v| v.1.net == *net && v.1.at == p) {
            let (lo, hi) = (v.from.min(v.to), v.from.max(v.to));
            if (lo..=hi).contains(&layer) {
                j.vias.push((*id, v.clone()));
            }
        }
        let span = j.vias.iter().flat_map(|(_, v)| [v.from, v.to]);
        let (lo, hi) = span.fold((layer, layer), |(lo, hi), l| (lo.min(l), hi.max(l)));
        for (id, t) in b.tracks.iter().filter(|t| t.1.net == *net) {
            let (a, b) = ends(t);
            if (lo..=hi).contains(&t.layer) && (a == p || b == p) {
                j.tracks.push((*id, t.clone()));
            }
        }
        let probe = Via {
            net: probe_net(),
            at: p,
            size: Nm(1),
            drill: Nm(1),
            from: lo,
            to: hi,
            locked: false,
            finish: Default::default(),
        };
        j.held = s.under(Copper::Via(&probe)).into_iter().find(|i| match i {
            Item::Pad(f, n) => s.pad_net(f, n) == net.as_ref(),
            Item::Track(id) => s
                .track(id)
                .is_some_and(|t| t.net == *net && (t.locked || self.frozen.contains(i))),
            Item::Via(id) => s.via(id).is_some_and(|v| {
                v.net == *net && (v.locked || v.at != p || self.frozen.contains(i))
            }),
            _ => false,
        });
        j
    }
    /// Moves a via or a joint, with every track that ends there, to the nearest free place.
    fn move_joint(
        &self,
        s: &State,
        p: Pt,
        layer: LayerId,
        net: &Option<NetName>,
    ) -> Result<Vec<Change>, String> {
        let j = self.at_joint(s, p, layer, net);
        let what = name_net(net);
        if let Some(i) = &j.held {
            return Err(format!("{what} is held by {}", s.name(Some(i))));
        }
        let board = s.p.board.as_ref().ok_or("The project has no board")?;
        let homes: Vec<&Zone> = (board.zones.values())
            .filter(|z| !z.keepout && z.net == *net && in_ring(p, &z.outline))
            .collect();
        let mut obst = Obstacles::default();
        if self.scan_joint(s, &j, net, p, &mut obst).0 {
            return Ok(vec![]);
        }
        let mut spots = Vec::new();
        for _ in 0..12 {
            if !self.spend() {
                break;
            }
            let area = obst.area(s);
            let mut grew = false;
            for at in exits(&area, p).into_iter().take(24) {
                let r = self.scan_joint(s, &j, net, at, &mut obst);
                grew |= r.1;
                let home = homes.iter().all(|z| in_ring(at, &z.outline));
                if r.0 && home && holes_fit(board, &j, at) {
                    spots.push(at);
                }
                if spots.len() == 2 {
                    break;
                }
            }
            if !spots.is_empty() || !grew {
                break;
            }
        }
        if spots.is_empty() {
            let by = obst.blame(self, s);
            return Err(format!("No room to move {what}: blocked by {by}"));
        }
        Ok((spots.into_iter())
            .map(|at| self.joint_at(s, &j, p, at))
            .collect())
    }
    /// Is the joint free at this place, and did the look find a new obstacle?
    fn scan_joint(
        &self,
        s: &State,
        j: &Joint,
        net: &Option<NetName>,
        at: Pt,
        obst: &mut Obstacles,
    ) -> (bool, bool) {
        let vias = j.vias.iter().map(|(_, v)| {
            let v = Via { at, ..v.clone() };
            (hits(&s.drc, Copper::Via(&v)), v.size)
        });
        let tracks = j.tracks.iter().map(|(_, t)| {
            let t = point(t, at);
            (hits(&s.drc, Copper::Track(&t)), t.width)
        });
        let (mut free, mut grew) = (true, false);
        for (found, size) in vias.chain(tracks) {
            for f in found.iter().filter(|f| self.blocks(s, f)) {
                free = false;
                grew |= obst.add(f, self.keep(s, net, f) + size.0 as f64 / 2.0);
            }
        }
        (free, grew)
    }
    /// The board with the joint moved from p to `at`.
    fn joint_at(&self, s: &State, j: &Joint, p: Pt, at: Pt) -> Change {
        let mut next = s.p.clone();
        if let Some(b) = &mut next.board {
            for (id, _) in &j.vias {
                if let Some(v) = b.vias.get_mut(id) {
                    v.at = at;
                }
            }
            b.tracks.retain(|k, _| !j.tracks.iter().any(|t| t.0 == *k));
        }
        let mut groups = vec![j.vias.iter().map(|v| Item::Via(v.0)).collect()];
        for (_, t) in &j.tracks {
            let old = line_from(t, p);
            let (a, q) = (old[0], old[1]);
            let (dx, dy) = (q.x.0 - at.x.0, q.y.0 - at.y.0);
            let d = dx.abs().min(dy.abs());
            let bend = Pt::new(dx.signum() * d, dy.signum() * d);
            // Leave the new place at 45 degrees and rejoin the old line, or the other way round.
            let bends = if is_45(a, q) {
                vec![at + bend, q - bend]
            } else {
                vec![q]
            };
            let ways: Vec<Vec<Pt>> = (bends.into_iter())
                .map(|m| simplify(&[&[at, m], &old[1..]].concat()))
                .collect();
            let free = |l: &&Vec<Pt>| {
                let mut found = lines(t, l)
                    .into_iter()
                    .flat_map(|x| hits(&s.drc, Copper::Track(&x)));
                !found.any(|f| self.blocks(s, &f))
            };
            let line = match ways.iter().find(free) {
                Some(l) => l.clone(),
                None => {
                    (self.avoid(s, &ways[0], t, Way::Shortest)).unwrap_or_else(|_| ways[0].clone())
                }
            };
            groups.push(insert(&mut next, lines(t, &line)));
        }
        (next, groups)
    }
}
/// Everything of one net that ends at one point.
#[derive(Default)]
struct Joint {
    vias: Vec<(ViaId, Via)>,
    tracks: Vec<(TrackId, Track)>,
    /// Copper there that cannot move.
    held: Option<Item>,
}
fn holes_fit(b: &Board, j: &Joint, at: Pt) -> bool {
    let moved: BTreeSet<ViaId> = j.vias.iter().map(|v| v.0).collect();
    if moved.is_empty() {
        return true;
    }
    let mut b = Board {
        vias: b.vias.clone(),
        footprints: b.footprints.clone(),
        ..Default::default()
    };
    for (id, v) in &mut b.vias {
        if moved.contains(id) {
            v.at = at;
        }
    }
    hole_hit(&b, &moved).is_none()
}
fn name_net(n: &Option<NetName>) -> String {
    n.as_ref().map_or("unnamed copper".into(), |n| n.0.clone())
}
