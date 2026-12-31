//! Differential pairs for `autoroute`. A pair is laid before the other nets: the search leads one track as wide as
//! both, and `interactive::pair` makes two of it. Where one layer has no way, both change it with vias side by side.
use super::interactive::{Edit, length, net_length, pair, strip, tune_until};
use super::*;

/// Pads of the two nets farther apart than this are not one end of the pair.
const APART: f64 = 5_000_000.0;
/// Findings about a pair as a whole. They are reported and take no copper off the board.
pub const RULES: [&str; 3] = ["pair-gap", "pair-uncoupled", "length"];
/// Name of the track that stands for both.
const BOTH: &str = "\0pair";
const ENDS: [(&str, &str); 5] = [
    ("+", "-"),
    ("_P", "_N"),
    ("_p", "_n"),
    ("DP", "DM"),
    ("DP", "DN"),
];

/// One pad of each net, close together, and the layers that both are on.
struct End {
    pads: [Pt; 2],
    layers: Vec<LayerId>,
}
impl End {
    fn mid(&self) -> Pt {
        let [a, b] = self.pads;
        Pt::new((a.x + b.x).0 / 2, (a.y + b.y).0 / 2)
    }
}

/// Pairs by rule; then nets with a `pair_gap` of their own that belong together by name or as a class of two.
pub fn find(p: &Project, pins: &BTreeMap<NetName, Vec<Pt>>) -> Vec<(NetName, NetName)> {
    let mut out: Vec<(NetName, NetName)> = Vec::new();
    let mut add = |a: &NetName, b: &NetName| {
        let free = |n: &NetName| !out.iter().any(|o| o.0 == *n || o.1 == *n);
        let known = pins.contains_key(a) || pins.contains_key(b);
        if a != b && known && free(a) && free(b) {
            out.push((a.clone(), b.clone()));
        }
    };
    for r in p.rules.values().filter(|r| r.limits.pair_gap.is_some()) {
        if let Scope::Pair(a, b) = &r.scope {
            add(a, b);
        }
    }
    for c in p.classes.values().filter(|c| c.limits.pair_gap.is_some()) {
        if let [a, b] = &c.nets[..] {
            add(a, b);
        }
    }
    let of_net = |r: &&Rule| matches!(r.scope, Scope::Net(_)) && r.limits.pair_gap.is_some();
    let mut gap: BTreeSet<&NetName> = (p.rules.values().filter(of_net))
        .filter_map(|r| match &r.scope {
            Scope::Net(n) => Some(n),
            _ => None,
        })
        .collect();
    let classes = p.classes.values().filter(|c| c.limits.pair_gap.is_some());
    gap.extend(classes.flat_map(|c| &c.nets));
    for a in pins.keys() {
        for (plus, minus) in ENDS {
            let partner = (a.0.strip_suffix(plus)).map(|s| NetName(format!("{s}{minus}")));
            if let Some(b) =
                partner.filter(|b| pins.contains_key(b) && (gap.contains(a) || gap.contains(b)))
            {
                add(a, &b);
            }
        }
    }
    out
}

/// Lays the pair into `p`, out of the way of the copper in `avoid`. `lengths` has the last word on its length.
pub fn lay(
    p: &mut Project,
    (a, b): (&NetName, &NetName),
    cu: &[LayerId],
    avoid: &Edit,
    c: &Cancel,
) -> Result<(Vec<Track>, Vec<Via>), String> {
    let mut work = strip(p)?;
    put(&mut work, avoid.clone());
    let board = work.board.as_ref().ok_or("the project has no board")?;
    if (board.tracks.values().map(|t| &t.net))
        .chain(board.vias.values().map(|v| &v.net))
        .any(|n| n.as_ref().is_some_and(|n| n == a || n == b))
    {
        return Err("one of them already has tracks".into());
    }
    let ends = ends(board, cu, (a, b));
    if ends.len() < 2 {
        return Err("their pads do not lie side by side at two ends".into());
    }
    // The shortest tree over the ends.
    let mut tree = vec![0];
    while tree.len() < ends.len() {
        let links = tree
            .iter()
            .flat_map(|i| (0..ends.len()).map(move |j| (*i, j)));
        let links = links.filter(|l| !tree.contains(&l.1));
        let near = links.min_by_key(|(i, j)| (dist(ends[*i].mid(), ends[*j].mid()) as i64, *i, *j));
        let Some((i, j)) = near else { break };
        let edit = link(&work, (a, b), (&ends[i], &ends[j]), cu, c)?;
        put(&mut work, edit);
        tree.push(j);
    }
    let wrong = |p: &Project, codes: &[&str]| wrong(p, (a, b), codes, c);
    if let Some(why) = wrong(&work, &RULES[..2]) {
        return Err(why);
    }
    let mut uneven = wrong(&work, &RULES[2..]);
    // Near the pads the gap need not be held; a meander elsewhere must stand off far enough.
    for near in [true, false] {
        if uneven.is_some()
            && let Some(even) = even(&work, (a, b), &ends, near, c)
            && wrong(&even, &RULES).is_none()
        {
            (work, uneven) = (even, None);
        }
    }
    let Some(done) = work.board else {
        return Err("the project has no board".into());
    };
    let new = done.tracks.into_iter();
    let ours = |t: &Track| t.net.as_ref().is_some_and(|n| n == a || n == b);
    let mut new: Vec<Track> = new.map(|t| t.1).filter(ours).collect();
    new.sort_by_key(|t| (t.net.clone(), t.layer, flatten(&t.seg)));
    let ours = |v: &Via| v.net.as_ref().is_some_and(|n| n == a || n == b);
    let mut vias: Vec<Via> = done.vias.into_values().filter(ours).collect();
    vias.sort_by_key(|v| (v.net.clone(), v.at));
    let edit = Edit {
        tracks: new.clone(),
        vias: vias.clone(),
        ..Default::default()
    };
    put(p, edit);
    Ok((new, vias))
}
/// The first finding with one of the codes on the tracks of the two nets.
fn wrong(p: &Project, (a, b): (&NetName, &NetName), codes: &[&str], c: &Cancel) -> Option<String> {
    let ours = |f: &Finding| {
        f.subjects.iter().any(|i| match i {
            Item::Net(n) => n == a || n == b,
            Item::Track(t) => (p.board.as_ref())
                .and_then(|b| b.tracks.get(t)?.net.as_ref())
                .is_some_and(|n| n == a || n == b),
            _ => false,
        })
    };
    let found = Drc::new(p).check(c).into_iter();
    found
        .filter(|f| codes.contains(&f.code.as_str()) && ours(f))
        .map(|f| f.message)
        .next()
}
/// Ids in the order of laying: random ones would change the order in which the router sees the tracks.
fn add(all: &mut BTreeMap<TrackId, Track>, t: Track) {
    let next = all
        .last_key_value()
        .map_or(Some(0), |l| l.0.0.checked_add(1));
    let id = next.or_else(|| (0..).find(|i| !all.contains_key(&TrackId(*i))));
    all.extend(id.map(|i| (TrackId(i), t)));
}
pub fn put(p: &mut Project, e: Edit) {
    if let Some(b) = &mut p.board {
        b.tracks.retain(|id, _| !e.remove.contains(id));
        e.tracks.into_iter().for_each(|t| add(&mut b.tracks, t));
        for v in e.vias {
            let id = (0..).map(ViaId).find(|i| !b.vias.contains_key(i));
            b.vias.extend(id.map(|i| (i, v)));
        }
    }
}
fn ends(board: &Board, cu: &[LayerId], (a, b): (&NetName, &NetName)) -> Vec<End> {
    let shapes = board_shapes(board, cu);
    let pads = |n: &NetName| -> Vec<(Pt, &[usize])> {
        let own = shapes.iter().filter(|s| s.pad && s.net.as_ref() == Some(n));
        own.flat_map(|s| s.anchors.iter().map(|p| (*p, &s.layers[..])))
            .collect()
    };
    let (pa, pb) = (pads(a), pads(b));
    let mut near: Vec<(i64, usize, usize)> = Vec::new();
    for (i, p) in pa.iter().enumerate() {
        near.extend(
            pb.iter()
                .enumerate()
                .map(|(j, q)| (dist(p.0, q.0) as i64, i, j)),
        );
    }
    near.sort_unstable();
    let (mut used, mut out) = ((BTreeSet::new(), BTreeSet::new()), Vec::new());
    for (d, i, j) in near {
        if d == 0 || d as f64 > APART || used.0.contains(&i) || used.1.contains(&j) {
            continue;
        }
        used.0.insert(i);
        used.1.insert(j);
        let both = pa[i].1.iter().filter(|l| pb[j].1.contains(l));
        out.push(End {
            pads: [pa[i].0, pb[j].0],
            layers: both.map(|l| cu[*l]).collect(),
        });
    }
    out
}
/// The board without the pair; one net as wide as both takes its place.
struct Wide {
    q: Project,
    both: NetName,
    /// The wider of the two tracks, the gap, both tracks with the gap, and the clearance around them.
    track: Nm,
    gap: Nm,
    wide: Nm,
    clear: Nm,
    /// Size, drill, and distance between the two vias.
    via: (Nm, Nm, Nm),
}
/// `narrow`: a track width to try instead of the one from the rules at `at`.
fn widen(
    p: &Project,
    (a, b): (&NetName, &NetName),
    at: Pt,
    narrow: Option<Nm>,
) -> Result<Wide, String> {
    let drc = Drc::new(p);
    let limits = [a, b].map(|n| drc.limits_for(Some(n), F_CU, at));
    let [wa, wb] = limits.each_ref().map(|l| narrow.unwrap_or(width(l)));
    let own = p.rules.values().find_map(|r| match &r.scope {
        Scope::Pair(x, y) if (x, y) == (a, b) || (x, y) == (b, a) => r.limits.pair_gap,
        _ => None,
    });
    let gap = own
        .or(limits[0].pair_gap.max(limits[1].pair_gap))
        .unwrap_or(Nm(200_000));
    let wide = Nm(2 * wa.max(wb).0 + gap.0);
    let clear = limits
        .iter()
        .filter_map(|l| l.clearance)
        .max()
        .unwrap_or_default();
    let most = |f: fn(&Limits) -> Nm| limits.iter().map(f).fold(Nm(0), Nm::max);
    let drill = most(|l| l.via.unwrap_or((Nm(800_000), Nm(400_000))).1);
    let ring = most(|l| l.annular.unwrap_or_default());
    let size = most(|l| l.via.unwrap_or((Nm(800_000), Nm(400_000))).0).max(drill + ring + ring);
    let between = drc.need(Some(a), Some(b), at);
    // Centre to centre; the last bit is for rounding on slanted axes.
    let apart = (size + between)
        .max(drill + cc_drc::HOLE_GAP)
        .max(wa.max(wb) + gap)
        + Nm(20);
    let both = NetName(BOTH.into());
    let mut q = p.clone();
    let board = q.board.as_mut().ok_or("the project has no board")?;
    let ours = |n: &Option<NetName>| n.as_ref().is_some_and(|n| n == a || n == b);
    board.tracks.retain(|_, t| !ours(&t.net));
    for f in board.footprints.values_mut() {
        let nets = &f.nets;
        f.footprint
            .pads
            .retain(|p| !nets.get(&p.number).is_some_and(|n| n == a || n == b));
    }
    let limits = Limits {
        width: Some((wide, wide, wide)),
        clearance: Some(clear),
        via: Some((size + apart, drill + apart)),
        ..Default::default()
    };
    let id = (0..)
        .map(RuleId)
        .find(|i| !q.rules.contains_key(i))
        .unwrap_or(RuleId(0));
    let scope = Scope::Net(both.clone());
    q.rules.insert(
        id,
        Rule {
            name: String::new(),
            scope,
            limits,
        },
    );
    Ok(Wide {
        q,
        both,
        track: wa.max(wb),
        gap,
        wide,
        clear,
        via: (size, drill, apart),
    })
}
/// The shortest way between two ends that passes the design rules.
fn link(
    p: &Project,
    (a, b): (&NetName, &NetName),
    (from, to): (&End, &End),
    cu: &[LayerId],
    c: &Cancel,
) -> Result<Edit, String> {
    let w = widen(p, (a, b), from.mid(), None)?;
    let (q, both, wide, clear) = (&w.q, &w.both, w.wide, w.clear);
    let drc = Drc::new(q);
    let board = q.board.as_ref().ok_or("the project has no board")?;
    let shared: Vec<LayerId> = from
        .layers
        .iter()
        .filter(|l| to.layers.contains(l))
        .copied()
        .collect();
    let mut lane = Lane {
        nets: (a, b),
        gap: (w.gap + w.track).0 as f64,
        wide: wide.0 as f64,
        via: w.via,
        cu,
        why: None,
        // Ends this close are not worth four vias.
        left: if dist(from.mid(), to.mid()) < 3e6 {
            0
        } else {
            300
        },
        c,
    };
    let order = [both];
    let bed = |layers: &[LayerId]| -> Result<(Grid, Vec<Shape>), String> {
        let g = pick_grid(q, board, layers, &CELLS, &drc, &order, c)?;
        Ok((g, board_shapes(board, layers)))
    };
    for layer in &shared {
        let (g, base) = bed(&[*layer])?;
        let r = auto::Router::new(q, &g, &drc, (&base, &[]), &order, (1, false), c);
        if let Some((_, e)) = lane.run(p, (from, to), *layer, &r)? {
            return Ok(e);
        }
    }
    // No layer has a way of its own. Planes stay whole: a pair changes only to layers without a pour.
    let poured = |l: &LayerId| {
        let on = |z: &Zone| !z.keepout && z.layers.contains(l);
        *l != F_CU && *l != B_CU && board.zones.values().any(on)
    };
    let free: Vec<LayerId> = cu.iter().filter(|l| !poured(l)).copied().collect();
    if free.len() > 1 {
        let one: Vec<(Grid, Vec<Shape>)> =
            (free.iter().map(|l| bed(&[*l]))).collect::<Result<_, _>>()?;
        let beds: Vec<_> = (free.iter().zip(&one))
            .map(|(l, (g, base))| {
                let r = auto::Router::new(q, g, &drc, (base, &[]), &order, (1, false), c);
                (*l, r)
            })
            .collect();
        let (g, base) = bed(&free)?;
        let r = auto::Router::new(q, &g, &drc, (&base, &[]), &order, (10, false), c);
        let on = |e: &End| -> Vec<usize> {
            let at = |l: &LayerId| free.iter().position(|f| f == l);
            e.layers.iter().filter_map(at).collect()
        };
        let (la, lb) = (on(from), on(to));
        let mut seen = Vec::new();
        let ways = MORE.iter().flat_map(|m| SIDES.map(|(s, t)| (s, t, *m)));
        for (s, t, more) in ways {
            let ends = [
                (lane.out(from, s, more), &la[..]),
                (lane.out(to, t, more), &lb[..]),
            ];
            let Some((first, steps)) = r.changes(ends) else {
                continue;
            };
            if steps.is_empty() || steps.len() > 3 || seen.contains(&steps) {
                continue;
            }
            let steps_on: Vec<(Pt, LayerId)> = steps.iter().map(|s| (s.0, free[s.1])).collect();
            seen.push(steps);
            if let Some((_, e)) = lane.chain(&beds, p, (from, to), free[first], &steps_on)? {
                return Ok(e);
            }
        }
    }
    Err(lane.why.unwrap_or_else(|| {
        format!(
            "no way is wide enough for both tracks ({} mm, and {} mm clearance on each side)",
            wide.to_mm(),
            clear.to_mm()
        )
    }))
}
/// How much farther than needed the pair runs straight out of an end.
const MORE: [f64; 4] = [0.0, 500_000.0, 1_500_000.0, 3_000_000.0];
const SIDES: [(f64, f64); 4] = [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)];
/// The search for the way of one pair between two ends.
struct Lane<'a> {
    nets: (&'a NetName, &'a NetName),
    /// Between the centres of the tracks, and over both.
    gap: f64,
    wide: f64,
    /// Size, drill, and distance between the two vias.
    via: (Nm, Nm, Nm),
    cu: &'a [LayerId],
    why: Option<String>,
    /// Lanes to try before giving up.
    left: u32,
    c: &'a Cancel,
}
impl Lane<'_> {
    /// A place in front of the end. The pair runs straight that far before it may turn.
    fn out(&self, e: &End, side: f64, more: f64) -> Pt {
        let ([a, b], m) = (e.pads, e.mid());
        let (dx, dy) = ((b.x - a.x).0 as f64, (b.y - a.y).0 as f64);
        let ahead = ((dx.hypot(dy) - self.gap) / 2.0).abs() + self.wide / 2.0 + 100_000.0;
        let k = side * (ahead + more) / dx.hypot(dy);
        m + Pt::new((-dy * k).round() as i64, (dx * k).round() as i64)
    }
    /// The shortest way on one layer.
    fn run(
        &mut self,
        p: &Project,
        (from, to): (&End, &End),
        layer: LayerId,
        r: &auto::Router,
    ) -> Result<Option<(f64, Edit)>, String> {
        for more in MORE {
            let mut best: Option<(f64, Edit)> = None;
            for (s, t) in SIDES {
                if self.c.is_cancelled() {
                    return Err("cancelled".into());
                }
                let (a, b) = (self.out(from, s, more), self.out(to, t, more));
                let Some(line) = r.centre([from.mid(), a, b, to.mid()]) else {
                    continue;
                };
                match pair(p, self.nets.0, self.nets.1, layer, &line) {
                    Ok(e) => {
                        let len = e.tracks.iter().map(|t| length(&t.seg)).sum::<f64>();
                        if best.as_ref().is_none_or(|b| len < b.0) {
                            best = Some((len, e));
                        }
                    }
                    Err(e) => self.why = self.why.take().or(Some(e)),
                }
            }
            if best.is_some() {
                return Ok(best);
            }
        }
        Ok(None)
    }
    /// The way over the layer changes `steps`, each near its place, with the vias across the direction of the pair.
    fn chain(
        &mut self,
        beds: &[(LayerId, auto::Router)],
        p: &Project,
        (from, to): (&End, &End),
        layer: LayerId,
        steps: &[(Pt, LayerId)],
    ) -> Result<Option<(f64, Edit)>, String> {
        let Some((_, r)) = beds.iter().find(|b| b.0 == layer) else {
            return Ok(None);
        };
        let Some(&(near, next)) = steps.first() else {
            return self.run(p, (from, to), layer, r);
        };
        let (size, drill, apart) = self.via;
        let drc = Drc::new(p);
        let around = [500_000, 1_000_000, 2_000_000];
        let around = around
            .iter()
            .flat_map(|d| DIRS.map(|(x, y)| Pt::new(x * d, y * d)));
        for at in [Pt::default()].into_iter().chain(around).map(|d| near + d) {
            let mut best: Option<(f64, Edit)> = None;
            for (x, y) in DIRS {
                let k = apart.0 as f64 / 2.0 / (x as f64).hypot(y as f64);
                let v = Pt::new((x as f64 * k).ceil() as i64, (y as f64 * k).ceil() as i64);
                let pads = [at + v, at - v];
                let via = |(n, at): (&NetName, Pt)| Via {
                    net: Some(n.clone()),
                    at,
                    size,
                    drill,
                    from: self.cu[0],
                    to: self.cu[self.cu.len() - 1],
                    locked: false,
                    finish: Default::default(),
                };
                let vias = [(self.nets.0, pads[0]), (self.nets.1, pads[1])].map(via);
                if self.left == 0 || !vias.iter().all(|v| drc.room_for_via(v)) {
                    continue;
                }
                self.left -= 1;
                let mid = End {
                    pads,
                    layers: self.cu.to_vec(),
                };
                let mut q = p.clone();
                let mut edit = Edit {
                    vias: vias.to_vec(),
                    ..Default::default()
                };
                put(&mut q, edit.clone());
                let Some((one, e)) = self.run(&q, (from, &mid), layer, r)? else {
                    continue;
                };
                put(&mut q, e.clone());
                edit.tracks.extend(e.tracks);
                let Some((two, e)) = self.chain(beds, &q, (&mid, to), next, &steps[1..])? else {
                    continue;
                };
                edit.tracks.extend(e.tracks);
                edit.vias.extend(e.vias);
                if best.as_ref().is_none_or(|b| one + two < b.0) {
                    best = Some((one + two, edit));
                }
            }
            if best.is_some() {
                return Ok(best);
            }
        }
        Ok(None)
    }
}
/// Gives the shorter net a meander, near the pads or anywhere.
fn even(
    p: &Project,
    (a, b): (&NetName, &NetName),
    ends: &[End],
    by_pads: bool,
    c: &Cancel,
) -> Option<Project> {
    const STEP: i64 = 50_000;
    let near = cc_drc::PAIR_FANOUT.0 as f64;
    let board = p.board.as_ref()?;
    let (la, lb) = (net_length(board, a), net_length(board, b));
    let (short, goal) = if la < lb { (a, lb) } else { (b, la) };
    let mut q = p.clone();
    let tracks = &mut q.board.as_mut()?.tracks;
    let own: Vec<(TrackId, Track)> = (tracks.iter())
        .filter(|t| t.1.net.as_ref() == Some(short))
        .map(|(id, t)| (*id, t.clone()))
        .collect();
    let fan = |p: Pt| ends.iter().flat_map(|e| e.pads).any(|q| dist(p, q) < near);
    for (id, t) in own.into_iter().filter(|_| by_pads) {
        let Seg::Line { a, b } = t.seg else { continue };
        let (dx, dy) = ((b.x - a.x).0, (b.y - a.y).0);
        let long = dx.abs().max(dy.abs());
        // Whole steps keep the pieces on the line; a line at another angle stays as it is.
        let straight = dx == 0 || dy == 0 || dx.abs() == dy.abs();
        let at = |k: i64| match k * STEP {
            d if d >= long => b,
            d => a + Pt::new(dx.signum() * d, dy.signum() * d),
        };
        let count = if straight { long / STEP + 1 } else { 1 };
        let free = |k: i64| straight && fan(at(k)) && fan(at(k + 1));
        tracks.remove(&id);
        let mut start = 0;
        for k in 1..=count {
            if k == count || free(k) != free(start) {
                let piece = Track {
                    seg: Seg::Line {
                        a: at(start),
                        b: if k == count { b } else { at(k) },
                    },
                    locked: !free(start),
                    ..t.clone()
                };
                if at(start) != b {
                    add(tracks, piece);
                }
                start = k;
            }
        }
    }
    let edit = tune_until(&q, short, goal, c).ok()?;
    put(&mut q, edit);
    for t in q.board.as_mut()?.tracks.values_mut() {
        if t.net.as_ref() == Some(short) {
            t.locked = false;
        }
    }
    Some(q)
}

/// Cores to try per link, and ways to look at for them.
const CORES: usize = 6;
const LOOKS: u32 = 120;
/// Where parts, fine-pitch rows or doubled pads leave no room for the pair right up to its pads: the pair as such
/// between places near the ends, and single tracks, narrow ones beside fine pitch, from there to every pad.
/// The copper, and how far the two run single.
pub fn loose(
    p: &mut Project,
    (a, b): (&NetName, &NetName),
    cu: &[LayerId],
    avoid: &Edit,
    c: &Cancel,
) -> Result<(Vec<Track>, Vec<Via>, String), String> {
    let mut bare = strip(p)?;
    put(&mut bare, avoid.clone());
    let board = bare.board.as_ref().ok_or("the project has no board")?;
    let ends = ends(board, cu, (a, b));
    // Pads of one part are one place: the doubled pads of a connector are joined by single tracks.
    let part = |at: Pt| {
        let on = |f: &Placed| {
            let mut pads = f.footprint.pads.iter();
            pads.any(|p| place(p.at, f.at, f.rot, f.back) == at)
        };
        board.footprints.values().position(on)
    };
    let of: Vec<_> = ends.iter().map(|e| e.pads.map(part)).collect();
    let mut links: Vec<(i64, usize, usize)> = Vec::new();
    let mut joined: BTreeSet<_> = of.first().copied().into_iter().collect();
    loop {
        let from = (0..ends.len()).filter(|i| joined.contains(&of[*i]));
        let all = from.flat_map(|i| (0..ends.len()).map(move |j| (i, j)));
        let near = (all.filter(|l| !joined.contains(&of[l.1])))
            .map(|(i, j)| (dist(ends[i].mid(), ends[j].mid()) as i64, i, j))
            .min();
        let Some(l) = near else { break };
        joined.insert(of[l.2]);
        links.push(l);
    }
    if links.is_empty() {
        return Err("their pads do not lie side by side at two ends".into());
    }
    let mut cores: Vec<Vec<Edit>> = Vec::new();
    for (_, i, j) in &links {
        cores.push(middles(&bare, (a, b), (&ends[*i], &ends[*j]), c)?);
    }
    let len = |all: &[Track], n: &NetName| {
        let own = all.iter().filter(|t| t.net.as_ref() == Some(n));
        own.map(|t| length(&t.seg)).sum::<f64>()
    };
    let request = RouteRequest {
        scope: RouteScope::Nets(vec![a.clone(), b.clone()]),
        ..Default::default()
    };
    let plan = Plan {
        apart: Some(String::new()),
        ..Default::default()
    };
    let mut best: Option<(f64, Vec<Track>, Vec<Via>, f64)> = None;
    let mut why = None;
    let pads = board_shapes(board, cu);
    // The last round has no middle: ends close together need none.
    for k in 0..=2 * CORES {
        let core: Vec<Edit> = cores.iter().filter_map(|c| c.get(k).cloned()).collect();
        if core.is_empty() && k < 2 * CORES {
            continue;
        }
        let mut q = p.clone();
        core.iter().for_each(|e| put(&mut q, e.clone()));
        let mut full = q.clone();
        put(&mut full, avoid.clone());
        let r = attempt(&full, &request, &plan, &mut |_| {}, c);
        if c.is_cancelled() {
            return Err("cancelled".into());
        }
        if let Some(o) = r.open.first() {
            why = why.or(Some(format!("{} stays open: {}", o.pin, o.why)));
            continue;
        }
        let single = len(&r.tracks, a).max(len(&r.tracks, b));
        let rest = Edit {
            tracks: r.tracks,
            vias: r.vias,
            ..Default::default()
        };
        put(&mut q, rest.clone());
        const CODES: [&str; 5] = ["short", "clearance", "keepout", RULES[0], RULES[1]];
        // Without the pours: they make way.
        if let Some(e) = wrong(&strip(&q)?, (a, b), &CODES, c) {
            why = why.or(Some(e));
            continue;
        }
        let mut tracks: Vec<Track> = core.into_iter().flat_map(|e| e.tracks).collect();
        tracks.extend(rest.tracks);
        // A millimetre side by side is worth two of track, a via four, a loose end three.
        let ends = |t: &Track| {
            let e = flatten(&t.seg);
            [e[0], e[e.len() - 1]].map(|p| (t.net.clone(), p))
        };
        let mut count: BTreeMap<(Option<NetName>, Pt), usize> = BTreeMap::new();
        for e in tracks.iter().flat_map(ends) {
            *count.entry(e).or_default() += 1;
        }
        let held = |(n, at): &(Option<NetName>, Pt)| {
            let pad = |s: &Shape| s.pad && s.net == *n && s.dist_seg(*at, *at) == 0.0;
            rest.vias.iter().any(|v| v.at == *at) || pads.iter().any(pad)
        };
        let loose = count.iter().filter(|(e, n)| **n == 1 && !held(e)).count();
        let cost = len(&tracks, a)
            + len(&tracks, b)
            + single
            + 4e6 * rest.vias.len() as f64
            + 3e6 * loose as f64;
        if best.as_ref().is_none_or(|b| cost < b.0) {
            best = Some((cost, tracks, rest.vias, single));
        }
    }
    let Some((_, tracks, vias, single)) = best else {
        return Err(why.unwrap_or_else(|| "their ends leave no room".into()));
    };
    let new = Edit {
        tracks: tracks.clone(),
        vias: vias.clone(),
        ..Default::default()
    };
    put(p, new);
    let note = format!(
        "{} and {} are a pair, but {:.1} mm at their ends run as single tracks: the parts there leave no room for both",
        a.0,
        b.0,
        single / 1e6
    );
    Ok((tracks, vias, note))
}
/// Ways for the pair between places near two ends, both orders of the nets, the ones that reach farthest first.
fn middles(
    p: &Project,
    (a, b): (&NetName, &NetName),
    (from, to): (&End, &End),
    c: &Cancel,
) -> Result<Vec<Edit>, String> {
    let mut layers = from.layers.clone();
    layers.extend(to.layers.iter().filter(|l| !from.layers.contains(l)));
    let (m, z) = (from.mid(), to.mid());
    let w = widen(
        p,
        (a, b),
        m + Pt::new((z.x - m.x).0 / 2, (z.y - m.y).0 / 2),
        None,
    )?;
    let board = w.q.board.as_ref().ok_or("the project has no board")?;
    let (drc, real) = (Drc::new(&w.q), Drc::new(p));
    let ahead = w.wide.0 as f64 / 2.0 + 100_000.0;
    // Places in front of an end, those towards the other one.
    let gates = |e: &End, goal: Pt| -> Vec<(f64, Pt, Pt)> {
        let m = e.mid();
        let half = dist(e.pads[0], e.pads[1]) / 2.0;
        let mut out = Vec::new();
        for far in [500_000.0f64, 1_000_000.0, 1_800_000.0, 3_000_000.0] {
            for (x, y) in DIRS {
                let to_goal =
                    (goal.x - m.x).0 as f64 * x as f64 + (goal.y - m.y).0 as f64 * y as f64;
                if to_goal < 0.0 {
                    continue;
                }
                let at = |d: f64| {
                    let k = d / (x as f64).hypot(y as f64);
                    m + Pt::new((x as f64 * k) as i64, (y as f64 * k) as i64)
                };
                let far = far.max(half * 0.5);
                out.push((far, at(far), at(far + ahead)));
            }
        }
        out
    };
    let mut ways: Vec<_> = gates(from, z)
        .into_iter()
        .flat_map(|g| gates(to, m).into_iter().map(move |h| (g, h)))
        .collect();
    ways.sort_by(|x, y| {
        let far = |w: &((f64, Pt, Pt), (f64, Pt, Pt))| w.0.0 + w.1.0 + dist(w.0.2, w.1.2);
        far(x).total_cmp(&far(y))
    });
    let (mut out, mut looks) = (Vec::new(), LOOKS);
    for layer in layers {
        let order = [&w.both];
        let g = pick_grid(&w.q, board, &[layer], &CELLS, &drc, &order, c)?;
        let base = board_shapes(board, &[layer]);
        let r = auto::Router::new(&w.q, &g, &drc, (&base, &[]), &order, (1, false), c);
        let whole = p.board.as_ref().ok_or("the project has no board")?;
        let own = board_shapes(whole, &[layer]);
        for ((_, s, from), (_, e, to)) in &ways {
            if c.is_cancelled() {
                return Err("cancelled".into());
            }
            if looks == 0 || out.len() >= 2 * CORES {
                break;
            }
            looks -= 1;
            let Some(line) = r.centre([*s, *from, *to, *e]) else {
                continue;
            };
            for (x, y) in [(a, b), (b, a)] {
                let Ok(e) = pair(&w.q, x, y, layer, &line) else {
                    continue;
                };
                // The board of the search has no pads of the pair.
                let free = |t: &Track| {
                    let e = flatten(&t.seg);
                    // It ends inside a pad of its own or stays off it.
                    let grazes = |s: &&Shape| {
                        s.net == t.net
                            && s.dist_seg(e[0], e[1]) <= t.width.0 as f64 / 2.0
                            && s.dist_seg(e[0], e[0]).min(s.dist_seg(e[1], e[1])) > 0.0
                    };
                    let on = |s: &&Shape| s.pad && s.layers.contains(&0);
                    real.clearance(cc_drc::Copper::Track(t)).is_empty()
                        && !own.iter().filter(on).any(|s| grazes(&s))
                };
                if e.tracks.iter().all(free) {
                    out.push(e);
                }
            }
        }
    }
    Ok(out)
}
/// The widest track of the pair, in steps of 0.01 mm, for which there is a way with the gap of the rules.
pub fn widest(
    p: &Project,
    nets: (&NetName, &NetName),
    cu: &[LayerId],
    c: &Cancel,
) -> Option<String> {
    let bare = strip(p).ok()?;
    let ends = ends(bare.board.as_ref()?, cu, nets);
    let [from, to, ..] = &ends[..] else {
        return None;
    };
    let full = widen(&bare, nets, from.mid(), None).ok()?.track.0;
    let (mut lo, mut hi) = (5, full / 10_000);
    let mut found = None;
    while lo < hi && !c.is_cancelled() {
        let k = (lo + hi) / 2;
        let w = widen(&bare, nets, from.mid(), Some(Nm(k * 10_000))).ok()?;
        let layer = *from.layers.first()?;
        let drc = Drc::new(&w.q);
        let board = w.q.board.as_ref()?;
        let order = [&w.both];
        let g = pick_grid(&w.q, board, &[layer], &CELLS, &drc, &order, c).ok()?;
        let base = board_shapes(board, &[layer]);
        let r = auto::Router::new(&w.q, &g, &drc, (&base, &[]), &order, (1, false), c);
        let lane = Lane {
            nets,
            gap: (w.gap + w.track).0 as f64,
            wide: w.wide.0 as f64,
            via: w.via,
            cu,
            why: None,
            left: 0,
            c,
        };
        let way = |more: f64| {
            SIDES.into_iter().any(|(s, t)| {
                let (a, b) = (lane.out(from, s, more), lane.out(to, t, more));
                r.centre([from.mid(), a, b, to.mid()]).is_some()
            })
        };
        if MORE.into_iter().any(way) {
            found = Some((k, w.gap));
            lo = k + 1;
        } else {
            hi = k;
        }
    }
    let (k, gap) = found?;
    Some(format!(
        "tracks up to {} mm wide with a gap of {} mm would find a way",
        k as f64 / 100.0,
        gap.to_mm()
    ))
}
