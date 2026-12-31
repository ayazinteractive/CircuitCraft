//! A first placement: parts go one by one to the legal place with the shortest connections, then small random moves
//! that stay legal improve it. The same input gives the same result.
use super::groups::{arrange, groups, is_connector, turned};
use super::{Rect, edges, inside, sides, world};
use crate::run::{Res, bad, board, board_mut, err};
use cc_geom::{dist, dist_pt_seg, place};
use cc_model::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// Parts sit on this grid.
const GRID: i64 = 100_000;
/// A net of more parts than this is power: it is carried by a zone, not by its length.
const POWER: usize = 10;

/// The board as cells that are free or taken, with sums for quick questions about a rectangle.
struct Floor {
    lo: Pt,
    cell: i64,
    w: usize,
    h: usize,
    sums: [Vec<u32>; 2],
}
impl Floor {
    fn new(b: &Board, edge: &[(Pt, Pt)], fixed: &[&Placed]) -> Option<Floor> {
        let (lo, hi) = super::bounds(edge.iter().flat_map(|e| [e.0, e.1]))?;
        let (x, y) = (hi.x.0 - lo.x.0, hi.y.0 - lo.y.0);
        let cell = ((x as f64 * y as f64 / 400_000.0).sqrt() as i64).max(250_000);
        let (w, h) = ((x / cell + 1) as usize, (y / cell + 1) as usize);
        let mut taken = [vec![false; w * h], vec![false; w * h]];
        let at = |i: usize, k: usize| {
            lo + Pt::new(i as i64 * cell + cell / 2, k as i64 * cell + cell / 2)
        };
        let span = |r: Rect| {
            let f = |v: i64, n: usize| v.div_euclid(cell).clamp(0, n as i64) as usize;
            let xs = f(r.0.x.0 - lo.x.0, w)..f(r.1.x.0 - lo.x.0 + cell, w);
            (xs, f(r.0.y.0 - lo.y.0, h)..f(r.1.y.0 - lo.y.0 + cell, h))
        };
        for k in 0..h {
            // The crossings of one row with the edge.
            let y = at(0, k).y;
            let mut xs: Vec<f64> = (edge.iter())
                .filter(|(a, b)| (a.y > y) != (b.y > y))
                .map(|(a, b)| {
                    let t = (y.0 - a.y.0) as f64 / (b.y.0 - a.y.0) as f64;
                    a.x.0 as f64 + t * (b.x.0 - a.x.0) as f64
                })
                .collect();
            xs.sort_by(f64::total_cmp);
            for i in 0..w {
                let x = at(i, k).x.0 as f64;
                let out = xs.iter().filter(|v| **v < x).count() % 2 == 0;
                taken[0][k * w + i] = out;
                taken[1][k * w + i] = out;
            }
        }
        let mut near_line = |a: Pt, z: Pt, on: [bool; 2]| {
            let m = Pt::new(cell, cell);
            let Some((p, q)) = super::bounds([a, z]) else {
                return;
            };
            let (xs, ys) = span((p - m, q + m));
            for k in ys {
                for i in xs.clone() {
                    if dist_pt_seg(at(i, k), a, z) < cell as f64 * 0.75 {
                        (0..2).for_each(|s| taken[s][k * w + i] |= on[s]);
                    }
                }
            }
        };
        for (a, z) in edge {
            near_line(*a, *z, [true, true]);
        }
        let keep = b
            .zones
            .values()
            .filter(|z| z.keepout && z.outline.len() > 2);
        for z in keep.clone() {
            let on = [F_CU, B_CU].map(|l| z.layers.contains(&l));
            for (i, a) in z.outline.iter().enumerate() {
                near_line(*a, z.outline[(i + 1) % z.outline.len()], on);
            }
        }
        for z in keep {
            let on = [F_CU, B_CU].map(|l| z.layers.contains(&l));
            let Some(r) = super::bounds(z.outline.iter().copied()) else {
                continue;
            };
            let (xs, ys) = span(r);
            for k in ys {
                for i in xs.clone() {
                    if cc_geom::in_ring(at(i, k), &z.outline) {
                        (0..2).for_each(|s| taken[s][k * w + i] |= on[s]);
                    }
                }
            }
        }
        for f in fixed {
            let (on, (xs, ys)) = (sides(f), span(world(f)));
            for k in ys {
                for i in xs.clone() {
                    (0..2).for_each(|s| taken[s][k * w + i] |= on[s]);
                }
            }
        }
        let sums = taken.map(|t| {
            let mut s = vec![0; (w + 1) * (h + 1)];
            for k in 0..h {
                let mut row = 0;
                for i in 0..w {
                    row += u32::from(t[k * w + i]);
                    s[(k + 1) * (w + 1) + i + 1] = s[k * (w + 1) + i + 1] + row;
                }
            }
            s
        });
        Some(Floor {
            lo,
            cell,
            w,
            h,
            sums,
        })
    }
    fn free(&self, r: Rect, on: [bool; 2]) -> bool {
        let (a, z) = (r.0 - self.lo, r.1 - self.lo);
        let end = |v: i64| (v + self.cell - 1).div_euclid(self.cell);
        let (x0, y0) = (a.x.0.div_euclid(self.cell), a.y.0.div_euclid(self.cell));
        let (x1, y1) = (end(z.x.0), end(z.y.0));
        if x0 < 0 || y0 < 0 || x1 > self.w as i64 || y1 > self.h as i64 {
            return false;
        }
        let at = |s: &[u32], x: i64, y: i64| s[y as usize * (self.w + 1) + x as usize];
        (0..2).filter(|i| on[*i]).all(|i| {
            let s = &self.sums[i];
            at(s, x1, y1) + at(s, x0, y0) == at(s, x1, y0) + at(s, x0, y1)
        })
    }
}
struct Part {
    id: FootprintId,
    on: [bool; 2],
    /// For each quarter turn: the courtyard around the origin, and the pads.
    yard: [Rect; 4],
    pins: [Vec<Pt>; 4],
    /// Of each pin: its net.
    nets: Vec<usize>,
    own_nets: Vec<usize>,
    connector: bool,
    /// The pin of another part this one belongs next to.
    near: Option<(Other, usize)>,
    area: f64,
}
#[derive(Clone, Copy)]
enum Other {
    Part(usize),
    At(Pt),
}
#[derive(Default)]
struct Net {
    pins: Vec<(usize, usize)>,
    fixed: Option<Rect>,
    weight: f64,
}
struct Layout<'a> {
    floor: Floor,
    edge: &'a [(Pt, Pt)],
    centre: Pt,
    parts: Vec<Part>,
    nets: Vec<Net>,
    at: Vec<Option<(Pt, usize)>>,
    gap: i64,
}
impl Layout<'_> {
    fn rect(&self, i: usize, (q, turn): (Pt, usize)) -> Rect {
        let (lo, hi) = self.parts[i].yard[turn];
        (q + lo, q + hi)
    }
    /// Is there room, leaving out the parts of `skip`?
    fn fits(&self, i: usize, at: (Pt, usize), skip: usize) -> bool {
        let r = self.rect(i, at);
        let me = &self.parts[i];
        self.floor.free(r, me.on)
            && self.at.iter().enumerate().all(|(k, other)| {
                let Some(o) = other.filter(|_| k != i && k != skip) else {
                    return true;
                };
                let (o, on, g) = (self.rect(k, o), self.parts[k].on, Nm(self.gap));
                !(0..2).any(|s| me.on[s] && on[s])
                    || r.1.x + g <= o.0.x
                    || o.1.x + g <= r.0.x
                    || r.1.y + g <= o.0.y
                    || o.1.y + g <= r.0.y
            })
    }
    fn net_cost(&self, n: usize) -> f64 {
        let net = &self.nets[n];
        if net.weight == 0.0 {
            return 0.0;
        }
        let pins = net.pins.iter().filter_map(|(i, k)| {
            let (q, turn) = self.at[*i]?;
            Some(q + self.parts[*i].pins[turn][*k])
        });
        let (mut lo, mut hi) = net
            .fixed
            .unwrap_or((Pt::new(i64::MAX, i64::MAX), Pt::new(i64::MIN, i64::MIN)));
        for q in pins {
            lo = Pt {
                x: lo.x.min(q.x),
                y: lo.y.min(q.y),
            };
            hi = Pt {
                x: hi.x.max(q.x),
                y: hi.y.max(q.y),
            };
        }
        if hi.x < lo.x {
            return 0.0;
        }
        net.weight * ((hi.x.0 - lo.x.0) as f64 + (hi.y.0 - lo.y.0) as f64)
    }
    /// What the part costs apart from its nets.
    fn own_cost(&self, i: usize) -> f64 {
        let Some((q, turn)) = self.at[i] else {
            return 0.0;
        };
        let me = &self.parts[i];
        let (lo, hi) = self.rect(i, (q, turn));
        let mid = Pt::new((lo.x.0 + hi.x.0) / 2, (lo.y.0 + hi.y.0) / 2);
        let mut out = 0.0;
        if me.connector {
            // The opening is on the side away from the pads. The pull grows with the nets, or many of them would win.
            let pins = &me.pins[turn];
            let n = pins.len().max(1) as i64;
            let sum = pins.iter().fold(Pt::default(), |a, p| a + *p);
            let pads = q + Pt::new(sum.x.0 / n, sum.y.0 / n);
            let mouth = Pt {
                x: (mid.x + mid.x - pads.x).clamp(lo.x, hi.x),
                y: (mid.y + mid.y - pads.y).clamp(lo.y, hi.y),
            };
            let d = self.edge.iter().map(|(a, z)| dist_pt_seg(mouth, *a, *z));
            out += (4.0 + 1.5 * me.own_nets.len() as f64) * d.fold(f64::MAX, f64::min);
        } else {
            out += 0.02 * dist(mid, self.centre);
        }
        if let Some((other, pin)) = me.near {
            let target = match other {
                Other::At(p) => Some(p),
                Other::Part(k) => self.at[k].map(|(p, t)| p + self.parts[k].pins[t][pin]),
            };
            out += target.map_or(0.0, |p| 1.5 * dist(mid, p));
        }
        out
    }
    /// Everything that changes when these parts move.
    fn cost(&self, who: &[usize], followers: &[Vec<usize>]) -> f64 {
        let mut nets: Vec<usize> = Vec::with_capacity(16);
        let mut out = 0.0;
        for i in who {
            out += self.own_cost(*i);
            let hang = followers[*i].iter().filter(|k| !who.contains(k));
            out += hang.map(|k| self.own_cost(*k)).sum::<f64>();
            for n in &self.parts[*i].own_nets {
                if !nets.contains(n) {
                    nets.push(*n);
                }
            }
        }
        out + nets.into_iter().map(|n| self.net_cost(n)).sum::<f64>()
    }
}
struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    /// From 0 to 1.
    fn unit(&mut self) -> f64 {
        self.next() as f64 / (1_u64 << 53) as f64
    }
}
fn stop(c: &Cancel) -> Res<()> {
    if c.is_cancelled() {
        return Err(err("cancelled", "Cancelled"));
    }
    Ok(())
}
/// The open connections in millimetres, without the power nets that a zone will carry.
fn open_length(b: &Board) -> f64 {
    let mut users: BTreeMap<&NetName, usize> = BTreeMap::new();
    for f in b.footprints.values() {
        for n in f.nets.values().collect::<BTreeSet<_>>() {
            *users.entry(n).or_default() += 1;
        }
    }
    let rats = cc_net::ratsnest(b);
    let small = rats
        .iter()
        .filter(|r| users.get(&r.0).is_some_and(|n| *n <= POWER));
    small.map(|(_, a, z)| dist(*a, *z)).sum::<f64>() / 1e6
}

pub fn place_parts(
    next: &mut Arc<Project>,
    ids: &[FootprintId],
    seed: u64,
    cancel: &Cancel,
) -> Res<Value> {
    let b = board(next)?;
    let edge = edges(b);
    if edge.is_empty() {
        return Err(bad(
            "items",
            "The board has no outline yet; set one with board.outline first",
        ));
    }
    if ids.is_empty() {
        return Err(bad(
            "items",
            "There is no part to place: all are locked or have tracks",
        ));
    }
    let before = open_length(b);
    let index: HashMap<FootprintId, usize> = ids.iter().enumerate().map(|(i, x)| (*x, i)).collect();
    // What stays counts only where the board is; the rest of the heap has no place yet.
    let fixed: Vec<(&FootprintId, &Placed)> = (b.footprints.iter())
        .filter(|(id, f)| !index.contains_key(id) && inside(&edge, super::middle(f)))
        .collect();
    let still: Vec<&Placed> = fixed.iter().map(|x| x.1).collect();
    let Some(floor) = Floor::new(b, &edge, &still) else {
        return Err(bad("items", "The board outline has no area"));
    };
    let mut names: BTreeMap<&NetName, usize> = BTreeMap::new();
    for n in b.footprints.values().flat_map(|f| f.nets.values()) {
        let k = names.len();
        names.entry(n).or_insert(k);
    }
    let mut nets: Vec<Net> = names.iter().map(|_| Net::default()).collect();
    let mut users: Vec<BTreeSet<FootprintId>> = vec![BTreeSet::new(); nets.len()];
    let mut parts: Vec<Part> = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let Some(f) = b.footprints.get(id) else {
            continue;
        };
        let used: Vec<(&Pad, usize)> = (f.footprint.pads.iter())
            .filter_map(|p| Some((p, *names.get(f.nets.get(&p.number)?)?)))
            .collect();
        for (k, (_, n)) in used.iter().enumerate() {
            nets[*n].pins.push((i, k));
            users[*n].insert(*id);
        }
        let turn = |t: i32| Angle(f.rot.0.rem_euclid(360_000) + t * 90_000);
        let yard = [0, 1, 2, 3].map(|t| turned(f, t));
        let (w, h) = (yard[0].1.x.0 - yard[0].0.x.0, yard[0].1.y.0 - yard[0].0.y.0);
        parts.push(Part {
            id: *id,
            on: sides(f),
            yard,
            pins: [0, 1, 2, 3].map(|t| {
                let at = |p: &Pad| place(p.at, Pt::default(), turn(t), f.back);
                used.iter().map(|x| at(x.0)).collect()
            }),
            own_nets: used
                .iter()
                .map(|x| x.1)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            nets: used.into_iter().map(|x| x.1).collect(),
            connector: is_connector(f),
            near: None,
            area: w as f64 * h as f64,
        });
    }
    for (id, f) in &fixed {
        for p in &f.footprint.pads {
            if let Some(n) = f.nets.get(&p.number).and_then(|n| names.get(n)) {
                let q = place(p.at, f.at, f.rot, f.back);
                users[*n].insert(**id);
                nets[*n].fixed = Some(
                    nets[*n]
                        .fixed
                        .map_or((q, q), |r| super::shift::around(r, (q, q))),
                );
            }
        }
    }
    for (n, u) in nets.iter_mut().zip(&users) {
        n.weight = match u.len() {
            2..=POWER => 1.0 / (u.len() as f64 - 1.0).sqrt(),
            _ => 0.0,
        };
    }
    // Small parts stay at the pin of their IC they share a net with, several of them at different pins.
    let mut turn_of: HashMap<(FootprintId, usize), usize> = HashMap::new();
    for g in groups(next) {
        let Some(anchor) = g.anchor else { continue };
        for id in g.parts.iter().filter(|id| **id != anchor) {
            let Some(i) = index.get(id).copied() else {
                continue;
            };
            let nets_of: Vec<(usize, Other, usize)> = match index.get(&anchor) {
                Some(k) => {
                    let pins = parts[*k].nets.iter().enumerate();
                    pins.map(|(pin, n)| (*n, Other::Part(*k), pin)).collect()
                }
                None => (fixed.iter().filter(|x| *x.0 == anchor))
                    .flat_map(|(_, f)| f.footprint.pads.iter().map(move |p| (f, p)))
                    .filter_map(|(f, p)| {
                        let n = *names.get(f.nets.get(&p.number)?)?;
                        Some((n, Other::At(place(p.at, f.at, f.rot, f.back)), 0))
                    })
                    .collect(),
            };
            // The net with the fewest parts says most; ground says least.
            let shared = parts[i].own_nets.iter().copied();
            let shared = shared.filter(|n| nets_of.iter().any(|x| x.0 == *n));
            let Some(n) = shared.min_by_key(|n| users[*n].len()) else {
                continue;
            };
            let pins: Vec<_> = nets_of.into_iter().filter(|x| x.0 == n).collect();
            let turn = turn_of.entry((anchor, n)).or_default();
            let (_, other, pin) = pins[*turn % pins.len()];
            *turn += 1;
            parts[i].near = Some((other, pin));
        }
    }
    let count = parts.len();
    let mut followers: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (i, p) in parts.iter().enumerate() {
        if let Some((Other::Part(k), _)) = p.near {
            followers[k].push(i);
        }
    }
    let size = Pt::new(floor.w as i64 * floor.cell, floor.h as i64 * floor.cell);
    let centre = floor.lo + Pt::new(size.x.0 / 2, size.y.0 / 2);
    let mut l = Layout {
        floor,
        edge: &edge,
        centre,
        parts,
        nets,
        at: vec![None; count],
        gap: 0,
    };
    // As much space between the parts as the board has room for.
    let mut failed = Vec::new();
    for gap in [1_000_000, 500_000, 250_000, 0] {
        l.gap = gap;
        l.at = vec![None; count];
        failed = first(&mut l, &followers, cancel, gap > 0)?;
        if failed.is_empty() {
            break;
        }
    }
    improve(&mut l, &followers, seed, cancel)?;

    let b = board_mut(next)?;
    for (p, at) in l.parts.iter().zip(&l.at) {
        if let (Some((q, turn)), Some(f)) = (*at, b.footprints.get_mut(&p.id)) {
            f.at = q;
            f.rot = Angle((f.rot.0.rem_euclid(360_000) + turn as i32 * 90_000) % 360_000);
        }
    }
    let lost: Vec<FootprintId> = failed.iter().map(|i| l.parts[*i].id).collect();
    let name = |id: &FootprintId| b.footprints.get(id).map(|f| f.designator.clone());
    let unplaced: Vec<_> = lost.iter().filter_map(name).collect();
    let after = open_length(b);
    if !lost.is_empty() {
        arrange(vec![lost.clone()], b, &lost);
    }
    let gap = l.gap as f64 / 1e6;
    Ok(
        json!({"placed": count - lost.len(), "unplaced": unplaced, "gap_mm": gap,
        "connections_before_mm": before.round(), "connections_mm": after.round()}),
    )
}
/// Every part to the best free place, the most connected ones first. Returns those that found none; with `strict` it
/// gives up at the first of them.
fn first(
    l: &mut Layout,
    followers: &[Vec<usize>],
    cancel: &Cancel,
    strict: bool,
) -> Res<Vec<usize>> {
    let mut todo: Vec<usize> = (0..l.parts.len()).collect();
    let mut failed = Vec::new();
    // Pins on nets with a part that is placed already.
    let mut pull = vec![0.0_f64; l.parts.len()];
    for (i, p) in l.parts.iter().enumerate() {
        let known = p.own_nets.iter().filter(|n| l.nets[**n].fixed.is_some());
        pull[i] = known.map(|n| l.nets[*n].weight).sum();
    }
    while !todo.is_empty() {
        stop(cancel)?;
        let rank = |i: usize| {
            let p = &l.parts[i];
            // A small part waits for the one it belongs to.
            let waits = matches!(p.near, Some((Other::Part(k), _)) if l.at[k].is_none() && !failed.contains(&k));
            (!waits, p.connector, p.own_nets.len() > 3, pull[i], p.area)
        };
        let better = |a: &usize, b: &usize| {
            let (x, y) = (rank(todo[*a]), rank(todo[*b]));
            (x.0, x.1, x.2)
                .cmp(&(y.0, y.1, y.2))
                .then(x.3.total_cmp(&y.3))
                .then(x.4.total_cmp(&y.4))
                .then(b.cmp(a))
        };
        let Some(k) = (0..todo.len()).max_by(better) else {
            break;
        };
        let i = todo.swap_remove(k);
        let area = (l.floor.w * l.floor.h) as f64;
        let mut step = ((area / 4000.0).sqrt() as usize).max(1);
        let best = loop {
            let mut best: Option<(f64, (Pt, usize))> = None;
            for y in (0..l.floor.h).step_by(step) {
                for x in (0..l.floor.w).step_by(step) {
                    for turn in 0..4 {
                        let q =
                            l.floor.lo + Pt::new(x as i64 * l.floor.cell, y as i64 * l.floor.cell);
                        let snap = |v: i64| (v + GRID / 2).div_euclid(GRID) * GRID;
                        let at = (Pt::new(snap(q.x.0), snap(q.y.0)), turn);
                        if !l.fits(i, at, i) {
                            continue;
                        }
                        l.at[i] = Some(at);
                        let c = l.cost(&[i], followers);
                        l.at[i] = None;
                        if best.is_none_or(|b| c < b.0) {
                            best = Some((c, at));
                        }
                    }
                }
            }
            if best.is_some() || step == 1 {
                break best;
            }
            stop(cancel)?;
            step = (step / 2).max(1);
        };
        match best {
            Some((_, at)) => {
                l.at[i] = Some(at);
                for n in &l.parts[i].own_nets {
                    for (k, _) in &l.nets[*n].pins {
                        pull[*k] += l.nets[*n].weight;
                    }
                }
            }
            None => {
                failed.push(i);
                if strict {
                    return Ok(failed);
                }
            }
        }
    }
    Ok(failed)
}
/// Simulated annealing among legal placements.
fn improve(l: &mut Layout, followers: &[Vec<usize>], seed: u64, cancel: &Cancel) -> Res<()> {
    let live: Vec<usize> = (0..l.parts.len()).filter(|i| l.at[*i].is_some()).collect();
    if live.is_empty() {
        return Ok(());
    }
    let mut dice = Dice(seed ^ 0x9E37_79B9_7F4A_7C15);
    if dice.0 == 0 {
        dice.0 = 1;
    }
    // shortcut: a fixed number of tries, thousands of parts would need a budget that grows with them
    let tries = (live.len() * 16_000).clamp(20_000, 3_000_000);
    let wide = (l.floor.w.max(l.floor.h) as i64 * l.floor.cell) as f64;
    let all = live.iter().map(|i| l.own_cost(*i)).sum::<f64>()
        + (0..l.nets.len()).map(|n| l.net_cost(n)).sum::<f64>();
    let (mut now, mut least, mut kept) = (all, all, l.at.clone());
    for n in 0..tries {
        if n % 1024 == 0 {
            stop(cancel)?;
        }
        let k = n as f64 / tries as f64;
        let heat = 4e6 * (0.01_f64).powf(k);
        let reach = (wide * 0.5 * (0.01_f64).powf(k)).max(3.0 * GRID as f64);
        let i = live[dice.below(live.len())];
        let Some((q, turn)) = l.at[i] else { continue };
        let old = (i, l.at[i]);
        let mut second = None;
        let step = |d: &mut Dice| {
            let v = (d.unit() * 2.0 - 1.0) * reach;
            (v / GRID as f64).round() as i64 * GRID
        };
        let to = match dice.below(10) {
            0..=5 => (q + Pt::new(step(&mut dice), step(&mut dice)), turn),
            6 | 7 => (q, dice.below(4)),
            _ => {
                let j = live[dice.below(live.len())];
                let Some((p, t)) = l.at[j].filter(|_| i != j) else {
                    continue;
                };
                second = Some((j, Some((p, t)), (q, t)));
                (p, turn)
            }
        };
        if to == (q, turn) {
            continue;
        }
        let skip = second.map_or(i, |s| s.0);
        let pair = [i, skip];
        let who = &pair[..1 + usize::from(skip != i)];
        if !l.fits(i, to, skip) {
            continue;
        }
        let was = l.cost(who, followers);
        l.at[i] = Some(to);
        if let Some((j, _, to)) = second {
            if !l.fits(j, to, j) {
                l.at[i] = old.1;
                continue;
            }
            l.at[j] = Some(to);
        }
        let by = l.cost(who, followers) - was;
        if by <= 0.0 || dice.unit() < (-by / heat).exp() {
            now += by;
            if now < least - 1.0 {
                least = now;
                kept.clone_from(&l.at);
            }
        } else {
            l.at[i] = old.1;
            if let Some((j, back, _)) = second {
                l.at[j] = back;
            }
        }
    }
    l.at = kept;
    Ok(())
}
