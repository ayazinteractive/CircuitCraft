//! Differential pairs for `autoroute`. A pair is laid before the other nets: the search leads one track as wide as
//! both, and `interactive::pair` makes two of it.
use super::interactive::{Edit, net_length, pair, strip, tune};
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

/// Lays the pair into `p`. The tracks, and what is still wrong with their length.
pub fn lay(
    p: &mut Project,
    (a, b): (&NetName, &NetName),
    cu: &[LayerId],
    c: &Cancel,
) -> Result<(Vec<Track>, Option<String>), String> {
    let mut work = strip(p)?;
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
        let edit = link(&work, (a, b), (&ends[i], &ends[j]), c)?;
        put(&mut work, edit);
        tree.push(j);
    }
    let wrong = |p: &Project, codes: &[&str]| {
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
    };
    if let Some(why) = wrong(&work, &RULES[..2]) {
        return Err(why);
    }
    let mut note = wrong(&work, &RULES[2..]);
    // Near the pads the gap need not be held; a meander elsewhere must stand off far enough.
    for near in [true, false] {
        if note.is_some()
            && let Some(even) = even(&work, (a, b), &ends, near)
            && wrong(&even, &RULES).is_none()
        {
            (work, note) = (even, None);
        }
    }
    let Some(done) = work.board else {
        return Err("the project has no board".into());
    };
    let new = done.tracks.into_iter();
    let ours = |t: &Track| t.net.as_ref().is_some_and(|n| n == a || n == b);
    let mut new: Vec<Track> = new.map(|t| t.1).filter(ours).collect();
    new.sort_by_key(|t| (t.net.clone(), t.layer, flatten(&t.seg)));
    if let Some(b) = &mut p.board {
        new.iter().for_each(|t| add(&mut b.tracks, t.clone()));
    }
    Ok((new, note))
}
/// Ids in the order of laying: random ones would change the order in which the router sees the tracks.
fn add(all: &mut BTreeMap<TrackId, Track>, t: Track) {
    let next = all
        .last_key_value()
        .map_or(Some(0), |l| l.0.0.checked_add(1));
    let id = next.or_else(|| (0..).find(|i| !all.contains_key(&TrackId(*i))));
    all.extend(id.map(|i| (TrackId(i), t)));
}
fn put(p: &mut Project, e: Edit) {
    if let Some(b) = &mut p.board {
        b.tracks.retain(|id, _| !e.remove.contains(id));
        e.tracks.into_iter().for_each(|t| add(&mut b.tracks, t));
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
/// The shortest way between two ends that passes the design rules.
fn link(
    p: &Project,
    (a, b): (&NetName, &NetName),
    (from, to): (&End, &End),
    c: &Cancel,
) -> Result<Edit, String> {
    let drc = Drc::new(p);
    let limits = [a, b].map(|n| drc.limits_for(Some(n), F_CU, from.mid()));
    let [wa, wb] = limits.each_ref().map(width);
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
    // The board without the pair; one wide net takes its place.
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
    let drc = Drc::new(&q);
    let board = q.board.as_ref().ok_or("the project has no board")?;
    let shared: Vec<LayerId> = from
        .layers
        .iter()
        .filter(|l| to.layers.contains(l))
        .copied()
        .collect();
    if shared.is_empty() {
        return Err(
            "their ends are on different layers, and pairs are not led through vias".into(),
        );
    }
    let mut why = None;
    for layer in shared {
        let g = pick_grid(&q, board, &[layer], &CELLS, &drc, &[&both], c)?;
        let base = board_shapes(board, &[layer]);
        let order = [&both];
        let r = auto::Router::new(&q, &g, &drc, (&base, &[]), &order, 1, c);
        // How far the pair runs straight before it may turn.
        let ahead = |e: &End| {
            let half = dist(e.pads[0], e.pads[1]) / 2.0;
            (half - (gap + wa.max(wb)).0 as f64 / 2.0).abs() + wide.0 as f64 / 2.0 + 100_000.0
        };
        let out = |e: &End, side: f64, more: f64| {
            let ([a, b], m) = (e.pads, e.mid());
            let (dx, dy) = ((b.x - a.x).0 as f64, (b.y - a.y).0 as f64);
            let k = side * (ahead(e) + more) / dx.hypot(dy);
            m + Pt::new((-dy * k).round() as i64, (dx * k).round() as i64)
        };
        for more in [0.0, 500_000.0, 1_500_000.0, 3_000_000.0] {
            let mut best: Option<(i64, Edit)> = None;
            for (s, t) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                if c.is_cancelled() {
                    return Err("cancelled".into());
                }
                let way = [from.mid(), out(from, s, more), out(to, t, more), to.mid()];
                let Some(line) = r.centre(way) else {
                    continue;
                };
                match pair(p, a, b, layer, &line) {
                    Ok(e) => {
                        let len = |t: &Track| {
                            flatten(&t.seg)
                                .windows(2)
                                .map(|w| dist(w[0], w[1]))
                                .sum::<f64>()
                        };
                        let len = e.tracks.iter().map(len).sum::<f64>() as i64;
                        if best.as_ref().is_none_or(|b| len < b.0) {
                            best = Some((len, e));
                        }
                    }
                    Err(e) => why = why.or(Some(e)),
                }
            }
            if let Some((_, e)) = best {
                return Ok(e);
            }
        }
    }
    Err(why.unwrap_or_else(|| {
        format!(
            "no way on one layer is wide enough for both tracks ({} mm, and {} mm clearance on each side)",
            wide.to_mm(),
            clear.to_mm()
        )
    }))
}
/// Gives the shorter net a meander, near the pads or anywhere.
fn even(p: &Project, (a, b): (&NetName, &NetName), ends: &[End], by_pads: bool) -> Option<Project> {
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
    let edit = tune(&q, short, goal).ok()?;
    put(&mut q, edit);
    for t in q.board.as_mut()?.tracks.values_mut() {
        if t.net.as_ref() == Some(short) {
            t.locked = false;
        }
    }
    Some(q)
}
