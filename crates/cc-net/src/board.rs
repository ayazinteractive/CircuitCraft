use crate::{Dsu, extract, peers};
use cc_geom::{dist, dist_seg_seg, in_ring, place};
use cc_model::*;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Piece of copper: thickened lines or a fill.
struct Copper<'a> {
    segs: Vec<(Pt, Pt)>,
    r: f64,
    layers: (u16, u16),
    fill: Option<Cow<'a, Poly>>,
    /// Where the ratsnest meets it; without any it joins what touches it but needs no connection of its own.
    anchors: Vec<Pt>,
}

fn touches(a: &Copper, b: &Copper, box_a: &Bounds, box_b: &Bounds) -> bool {
    let inside = |f: &Copper, o: &Copper| {
        f.fill.as_ref().is_some_and(|p| {
            o.segs
                .iter()
                .any(|s| in_ring(s.0, &p.outer) && !p.holes.iter().any(|h| in_ring(s.0, h)))
        })
    };
    a.layers.0 <= b.layers.1
        && b.layers.0 <= a.layers.1
        && (a.segs.iter().any(|s| {
            let near = seg_bounds(s, a.r);
            overlap(&near, box_b)
                && b.segs.iter().any(|t| {
                    let tb = seg_bounds(t, b.r);
                    overlap(&tb, box_a)
                        && overlap(&near, &tb)
                        && dist_seg_seg(s.0, s.1, t.0, t.1) <= a.r + b.r
                })
        }) || inside(a, b)
            || inside(b, a))
}

/// Bounding box as (min x, min y, max x, max y).
type Bounds = (f64, f64, f64, f64);
fn seg_bounds(s: &(Pt, Pt), r: f64) -> Bounds {
    let (a, b) = s;
    (
        a.x.0.min(b.x.0) as f64 - r,
        a.y.0.min(b.y.0) as f64 - r,
        a.x.0.max(b.x.0) as f64 + r,
        a.y.0.max(b.y.0) as f64 + r,
    )
}
fn overlap(a: &Bounds, b: &Bounds) -> bool {
    a.0 <= b.2 && b.0 <= a.2 && a.1 <= b.3 && b.1 <= a.3
}

/// Groups the pieces that touch: a sweep along x, so only pieces with overlapping boxes are measured.
fn connect(items: &[&Copper]) -> Dsu {
    let boxes: Vec<Bounds> = items
        .iter()
        .map(|c| {
            c.segs
                .iter()
                .map(|s| seg_bounds(s, c.r))
                .fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |a, b| {
                    (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
                })
        })
        .collect();
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|a, b| boxes[*a].0.total_cmp(&boxes[*b].0));
    let mut dsu = Dsu::new(items.len());
    let mut active: Vec<usize> = Vec::new();
    for i in order {
        active.retain(|j| boxes[*j].2 >= boxes[i].0);
        for &j in &active {
            if overlap(&boxes[i], &boxes[j])
                && dsu.find(i) != dsu.find(j)
                && touches(items[i], items[j], &boxes[i], &boxes[j])
            {
                dsu.union(i, j);
            }
        }
        active.push(i);
    }
    dsu
}

const NONE: usize = usize::MAX;
/// (distance, later anchor, earlier anchor)
type Edge = (f64, usize, usize);
fn order(a: &Edge, b: &Edge) -> std::cmp::Ordering {
    a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2)))
}

/// k-d tree node over `Nearest::order[from..to]`.
struct Node {
    from: usize,
    to: usize,
    lo: Pt,
    hi: Pt,
    /// `NONE` for a leaf; children come after their parent.
    children: (usize, usize),
    /// The group every anchor below belongs to, `NONE` when mixed.
    group: usize,
}
struct Nearest<'a> {
    anchors: &'a [(usize, Pt)],
    order: Vec<usize>,
    nodes: Vec<Node>,
    /// Group of each anchor.
    group: Vec<usize>,
}
impl Nearest<'_> {
    fn build(&mut self, from: usize, to: usize) -> usize {
        let anchors = self.anchors;
        let part = &mut self.order[from..to];
        let (mut lo, mut hi) = (Pt::new(i64::MAX, i64::MAX), Pt::new(i64::MIN, i64::MIN));
        for k in part.iter() {
            let q = anchors[*k].1;
            (lo.x, lo.y) = (lo.x.min(q.x), lo.y.min(q.y));
            (hi.x, hi.y) = (hi.x.max(q.x), hi.y.max(q.y));
        }
        let id = self.nodes.len();
        let half = part.len() / 2;
        let leaf = part.len() <= 8;
        if !leaf {
            let wide = hi.x.0 as f64 - lo.x.0 as f64 > hi.y.0 as f64 - lo.y.0 as f64;
            part.select_nth_unstable_by_key(half, |k| {
                let q = anchors[*k].1;
                if wide { q.x } else { q.y }
            });
        }
        self.nodes.push(Node {
            from,
            to,
            lo,
            hi,
            children: (NONE, NONE),
            group: NONE,
        });
        if !leaf {
            let left = self.build(from, from + half);
            let right = self.build(from + half, to);
            self.nodes[id].children = (left, right);
        }
        id
    }
    fn regroup(&mut self, dsu: &mut Dsu) {
        self.group = self.anchors.iter().map(|a| dsu.find(a.0)).collect();
        for id in (0..self.nodes.len()).rev() {
            let n = &self.nodes[id];
            let (l, r) = n.children;
            let same = |a: usize, b: usize| if a == b { a } else { NONE };
            let group = if l == NONE {
                let groups = self.order[n.from..n.to].iter().map(|k| self.group[*k]);
                groups.reduce(same).unwrap_or(NONE)
            } else {
                same(self.nodes[l].group, self.nodes[r].group)
            };
            self.nodes[id].group = group;
        }
    }
    /// Replaces `best` with the shortest edge from anchor `k` to another group, if it is shorter.
    fn search(&self, id: usize, k: usize, best: &mut Edge) {
        let p = self.anchors[k].1;
        let away = |id: usize| {
            let n = &self.nodes[id];
            let gap = |v: Nm, lo: Nm, hi: Nm| (lo.0 - v.0).max(v.0 - hi.0).max(0) as f64;
            gap(p.x, n.lo.x, n.hi.x).hypot(gap(p.y, n.lo.y, n.hi.y))
        };
        let n = &self.nodes[id];
        if n.group == self.group[k] || away(id) > best.0 {
            return;
        }
        let (l, r) = n.children;
        if l != NONE {
            let (first, second) = if away(l) <= away(r) { (l, r) } else { (r, l) };
            self.search(first, k, best);
            self.search(second, k, best);
            return;
        }
        for &m in &self.order[n.from..n.to] {
            let e = (dist(p, self.anchors[m].1), k.max(m), k.min(m));
            if self.group[m] != self.group[k] && order(&e, best).is_lt() {
                *best = e;
            }
        }
    }
}

/// Shortest edges that join the groups, sorted. Borůvka: every round each group but the largest takes its shortest
/// edge to another group.
fn spanning(anchors: &[(usize, Pt)], dsu: &mut Dsu) -> Vec<Edge> {
    let mut near = Nearest {
        anchors,
        order: (0..anchors.len()).collect(),
        nodes: Vec::new(),
        group: Vec::new(),
    };
    near.build(0, anchors.len());
    let mut out = Vec::new();
    loop {
        near.regroup(dsu);
        let mut size: BTreeMap<usize, usize> = BTreeMap::new();
        for g in &near.group {
            *size.entry(*g).or_default() += 1;
        }
        if size.len() < 2 {
            break;
        }
        let largest = size.iter().max_by_key(|x| x.1).map(|x| *x.0);
        let mut best: BTreeMap<usize, Edge> = BTreeMap::new();
        for (k, g) in near.group.iter().enumerate() {
            if Some(*g) != largest {
                let edge = best.entry(*g).or_insert((f64::INFINITY, NONE, NONE));
                near.search(0, k, edge);
            }
        }
        for e in best.into_values() {
            if e.1 != NONE && dsu.union(anchors[e.1].0, anchors[e.2].0) {
                out.push(e);
            }
        }
    }
    out.sort_by(order);
    out
}

fn ring(p: &[Pt]) -> impl Iterator<Item = (Pt, Pt)> + '_ {
    p.iter().copied().zip(p.iter().copied().cycle().skip(1))
}

fn pad_copper(f: &Placed, pad: &Pad) -> Vec<Copper<'static>> {
    let (w, h) = (pad.size.x.0 / 2, pad.size.y.0 / 2);
    // Every shape is a core grown by a radius: a segment for round pads, a rectangle or the polygon itself.
    let (core, r) = match &pad.shape {
        PadShape::Polygon(p) => (p.clone(), 0),
        PadShape::Round | PadShape::Oval => {
            let r = w.min(h);
            (vec![Pt::new(r - w, r - h), Pt::new(w - r, h - r)], r)
        }
        PadShape::Rect | PadShape::RoundRect { .. } => {
            let r = match pad.shape {
                PadShape::RoundRect { radius } => radius.0.clamp(0, w.min(h).max(0)),
                _ => 0,
            };
            let (x, y) = (w - r, h - r);
            let corners = [(-x, -y), (x, -y), (x, y), (-x, y)];
            (corners.map(|c| Pt::new(c.0, c.1)).to_vec(), r)
        }
    };
    let world = |q| place(place(q, pad.at, pad.rot, false), f.at, f.rot, f.back);
    let core: Vec<Pt> = core.into_iter().map(world).collect();
    let on = |layers| Copper {
        segs: ring(&core).collect(),
        r: r as f64,
        layers,
        fill: (core.len() > 2).then(|| {
            Cow::Owned(Poly {
                outer: core.clone(),
                holes: Vec::new(),
            })
        }),
        // The ring of an unplated pad is no terminal, and the layers are not joined there.
        anchors: if pad.drill.as_ref().is_some_and(|d| !d.plated) {
            Vec::new()
        } else {
            vec![world(Pt::default())]
        },
    };
    if pad.drill.as_ref().is_some_and(|d| d.plated) {
        return vec![on((F_CU.0, B_CU.0))];
    }
    pad.layers
        .iter()
        .filter(|l| l.0 <= B_CU.0)
        .map(|l| if f.back { B_CU.0 - l.0 } else { l.0 })
        .map(|l| on((l, l)))
        .collect()
}
fn track_copper(t: &Track) -> Copper<'static> {
    let path = flatten(&t.seg);
    Copper {
        segs: match path.as_slice() {
            [p] => vec![(*p, *p)],
            path => path.windows(2).map(|w| (w[0], w[1])).collect(),
        },
        r: t.width.0 as f64 / 2.0,
        layers: (t.layer.0, t.layer.0),
        fill: None,
        anchors: path,
    }
}
fn via_copper(v: &Via) -> Copper<'static> {
    Copper {
        segs: vec![(v.at, v.at)],
        r: v.size.0 as f64 / 2.0,
        layers: (v.from.0.min(v.to.0), v.from.0.max(v.to.0)),
        fill: None,
        anchors: vec![v.at],
    }
}

/// Shortest tree between the copper pieces that are not connected.
pub fn ratsnest(b: &Board) -> Vec<(NetName, Pt, Pt)> {
    let mut nets: BTreeMap<&NetName, Vec<Copper>> = BTreeMap::new();
    for f in b.footprints.values() {
        for pad in &f.footprint.pads {
            if let Some(net) = f.nets.get(&pad.number) {
                nets.entry(net).or_default().extend(pad_copper(f, pad));
            }
        }
    }
    for t in b.tracks.values() {
        if let Some(net) = &t.net {
            nets.entry(net).or_default().push(track_copper(t));
        }
    }
    for v in b.vias.values() {
        if let Some(net) = &v.net {
            nets.entry(net).or_default().push(via_copper(v));
        }
    }
    for z in b
        .zones
        .values()
        .filter(|z| !z.keepout && z.filled_at.is_some())
    {
        if let Some(net) = &z.net {
            for (l, p) in z
                .fill
                .iter()
                .flat_map(|(l, ps)| ps.iter().map(move |p| (l.0, p)))
            {
                nets.entry(net).or_default().push(Copper {
                    segs: ring(&p.outer)
                        .chain(p.holes.iter().flat_map(|h| ring(h)))
                        .collect(),
                    r: 0.0,
                    layers: (l, l),
                    fill: Some(Cow::Borrowed(p)),
                    anchors: p
                        .outer
                        .iter()
                        .chain(p.holes.iter().flatten())
                        .copied()
                        .collect(),
                });
            }
        }
    }
    let mut out = Vec::new();
    for (net, items) in nets {
        let mut dsu = connect(&items.iter().collect::<Vec<_>>());
        let anchors: Vec<(usize, Pt)> = items
            .iter()
            .enumerate()
            .flat_map(|(i, c)| c.anchors.iter().map(move |p| (i, *p)))
            .collect();
        for (_, k, j) in spanning(&anchors, &mut dsu) {
            out.push((net.clone(), anchors[j].1, anchors[k].1));
        }
    }
    out
}
fn new_board() -> Board {
    let layer = |id, name: &str, kind, t, epsilon_r| Layer {
        id,
        name: name.into(),
        kind,
        thickness: Nm(t),
        epsilon_r,
    };
    let c = [
        Pt::default(),
        Pt::mm(50.0, 0.0),
        Pt::mm(50.0, 40.0),
        Pt::mm(0.0, 40.0),
    ];
    Board {
        layers: vec![
            layer(F_CU, "F.Cu", LayerKind::Copper, 35_000, None),
            layer(B_CU, "B.Cu", LayerKind::Copper, 35_000, None),
            layer(B_SILK, "B.SilkS", LayerKind::Silk, 0, None),
            layer(F_SILK, "F.SilkS", LayerKind::Silk, 0, None),
            layer(B_MASK, "B.Mask", LayerKind::Mask, 10_000, None),
            layer(F_MASK, "F.Mask", LayerKind::Mask, 10_000, None),
            layer(EDGE, "Edge.Cuts", LayerKind::Edge, 0, None),
        ],
        outline: ring(&c)
            .map(|(a, b)| Drawing {
                layer: EDGE,
                width: Nm(100_000),
                kind: DrawingKind::Seg(Seg::Line { a, b }),
            })
            .collect(),
        ..Board::default()
    }
}

/// Local bounding box of the pads.
fn bounds(f: &Footprint) -> (Pt, Pt) {
    f.pads
        .iter()
        .fold((Pt::default(), Pt::default()), |(lo, hi), p| {
            let r = p.size.x.0.max(p.size.y.0) / 2;
            (
                Pt::new(lo.x.0.min(p.at.x.0 - r), lo.y.0.min(p.at.y.0 - r)),
                Pt::new(hi.x.0.max(p.at.x.0 + r), hi.y.0.max(p.at.y.0 + r)),
            )
        })
}

type PadNets = BTreeMap<(FootprintId, String), NetName>;

/// When pad nets change, moves routed copper and rules to the new names. Automatic names (N001…) can shift
/// when the schematic is edited, so copper is named after the pads it touches, not after its old name.
fn relabel(p: &mut Project, before: &PadNets, log: &mut Vec<String>) {
    let Some(b) = &mut p.board else { return };
    let mut targets: BTreeMap<NetName, BTreeMap<NetName, usize>> = BTreeMap::new();
    for ((id, pad), old) in before {
        if let Some(new) = b.footprints.get(id).and_then(|f| f.nets.get(pad)) {
            *targets
                .entry(old.clone())
                .or_default()
                .entry(new.clone())
                .or_default() += 1;
        }
    }
    if targets
        .iter()
        .all(|(old, new)| new.keys().all(|n| n == old))
    {
        return;
    }
    let only = |old: &NetName| {
        let t = targets.get(old)?;
        t.keys().next().filter(|_| t.len() == 1).cloned()
    };
    enum Id {
        Track(TrackId),
        Via(ViaId),
        Pad(NetName),
    }
    let mut nets: BTreeMap<NetName, Vec<(Id, Copper)>> = BTreeMap::new();
    for (id, t) in &b.tracks {
        if let Some(n) = &t.net {
            nets.entry(n.clone())
                .or_default()
                .push((Id::Track(*id), track_copper(t)));
        }
    }
    for (id, v) in &b.vias {
        if let Some(n) = &v.net {
            nets.entry(n.clone())
                .or_default()
                .push((Id::Via(*id), via_copper(v)));
        }
    }
    for ((id, number), old) in before {
        let (Some(f), Some(items)) = (b.footprints.get(id), nets.get_mut(old)) else {
            continue;
        };
        let Some(new) = f.nets.get(number) else {
            continue;
        };
        for pad in f.footprint.pads.iter().filter(|q| q.number == *number) {
            items.extend(
                pad_copper(f, pad)
                    .into_iter()
                    .map(|c| (Id::Pad(new.clone()), c)),
            );
        }
    }
    for (old, items) in nets {
        let mut dsu = connect(&items.iter().map(|x| &x.1).collect::<Vec<_>>());
        let mut votes: BTreeMap<usize, BTreeMap<&NetName, usize>> = BTreeMap::new();
        for (i, item) in items.iter().enumerate() {
            if let Id::Pad(n) = &item.0 {
                *votes.entry(dsu.find(i)).or_default().entry(n).or_default() += 1;
            }
        }
        for v in votes.values().filter(|v| v.len() > 1) {
            let names: Vec<_> = v.keys().map(|n| n.0.as_str()).collect();
            log.push(format!(
                "Copper of {} now joins separate nets ({}): reroute it",
                old.0,
                names.join(", ")
            ));
        }
        for (i, item) in items.iter().enumerate() {
            let vote = votes
                .get(&dsu.find(i))
                .and_then(|v| v.iter().max_by_key(|x| x.1));
            let Some(new) = vote.map(|x| (*x.0).clone()).or_else(|| only(&old)) else {
                continue;
            };
            match item.0 {
                Id::Track(id) => {
                    if let Some(t) = b.tracks.get_mut(&id) {
                        t.net = Some(new);
                    }
                }
                Id::Via(id) => {
                    if let Some(v) = b.vias.get_mut(&id) {
                        v.net = Some(new);
                    }
                }
                Id::Pad(_) => {}
            }
        }
    }
    for z in b.zones.values_mut() {
        let Some(t) = z.net.as_ref().and_then(|n| targets.get(n)) else {
            continue;
        };
        // The net most pads moved to; on a tie the old name stays.
        let best = t
            .iter()
            .max_by_key(|(n, c)| (**c, Some(*n) == z.net.as_ref()));
        if let Some((n, _)) = best {
            z.net = Some(n.clone());
        }
    }
    let rename = |n: &mut NetName| {
        if let Some(new) = only(n) {
            *n = new;
        }
    };
    p.classes
        .values_mut()
        .flat_map(|c| &mut c.nets)
        .for_each(rename);
    p.integrity
        .power
        .iter_mut()
        .map(|x| &mut x.net)
        .for_each(rename);
    // Two nets that became one keep the first setting.
    let mut seen = BTreeSet::new();
    p.integrity.power.retain(|x| seen.insert(x.net.clone()));
    for r in p.rules.values_mut() {
        match &mut r.scope {
            Scope::Net(n) => rename(n),
            Scope::Pair(a, b) => {
                rename(a);
                rename(b);
            }
            Scope::All | Scope::Area(_) => {}
        }
    }
    log.push("Updated net names of the routed copper".into());
}

/// Applies the schematic to the board; returns what changed as human-readable lines.
pub fn update_board(p: &mut Project) -> Vec<String> {
    let mut log = Vec::new();
    // The units of a component share a footprint; it is kept under the symbol that stands for them.
    let drawn = p.expanded().into_owned();
    let leads = drawn.leads();
    let lead = |id: SymbolId| leads.get(&id).copied().unwrap_or(id);
    let mut pins: HashMap<SymbolId, BTreeMap<String, NetName>> = HashMap::new();
    let nets = extract(&drawn).0;
    for net in &nets {
        for (_, r) in &net.pins {
            pins.entry(lead(r.symbol))
                .or_default()
                .insert(r.pin.clone(), net.name.clone());
        }
    }
    let mut want: BTreeMap<SymbolId, (String, Footprint)> = BTreeMap::new();
    let symbols = drawn.sheets.values().flat_map(|s| &s.symbols);
    for (&id, s) in symbols.filter(|x| lead(*x.0) == *x.0) {
        if let Some(f) = p.parts.get(&s.part).and_then(|q| q.footprint.clone()) {
            want.insert(id, (s.designator.clone(), f));
        }
    }
    let board = p.board.get_or_insert_with(|| {
        log.push("Created a 2-layer 50x40 mm board".into());
        new_board()
    });
    let before: PadNets = board
        .footprints
        .iter()
        .flat_map(|(id, f)| f.nets.iter().map(|(k, n)| ((*id, k.clone()), n.clone())))
        .collect();
    // Parts of a channel that is gone: what is drawn is still there, "R1" for "R1_CH3".
    let inside = p.sheets.iter().filter(|x| *x.0 != p.root);
    let inside: HashSet<&str> = inside
        .flat_map(|(_, s)| s.symbols.values().map(|y| y.designator.as_str()))
        .collect();
    let (mut stay, mut gone) = (BTreeSet::new(), BTreeSet::new());
    for f in board.footprints.values() {
        let ends = f.designator.match_indices('_').map(|x| x.0);
        let lost = f.symbol.is_some_and(|s| !leads.contains_key(&s))
            && ends.map(|i| &f.designator[..i]).any(|d| inside.contains(d));
        let set = if lost { &mut gone } else { &mut stay };
        set.extend(f.nets.values().cloned());
    }
    // A name someone wrote may still be there without them; an automatic one is another net now.
    let named: HashSet<&NetName> = nets.iter().map(|n| &n.name).collect();
    let auto = |n: &NetName| {
        let digits = n.0.strip_prefix('N').unwrap_or_default();
        !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
    };
    gone.retain(|n| !stay.contains(n) && (auto(n) || !named.contains(n)));
    let mut taken = HashSet::new();
    board.footprints.retain(|_, f| {
        f.symbol = f.symbol.map(lead);
        let keep = f
            .symbol
            .is_none_or(|s| want.contains_key(&s) && taken.insert(s));
        if !keep {
            log.push(format!("{} removed", f.designator));
        }
        keep
    });
    for f in board.footprints.values_mut() {
        let Some((id, (des, fp))) = f.symbol.and_then(|s| want.remove_entry(&s)) else {
            continue;
        };
        if f.designator != des {
            log.push(format!("{} renamed to {des}", f.designator));
            f.designator = des;
        }
        if f.footprint != fp {
            log.push(if f.footprint.name == fp.name {
                format!("{} footprint {} was updated", f.designator, fp.name)
            } else {
                format!("{} footprint changed to {}", f.designator, fp.name)
            });
            f.footprint = fp;
        }
        let nets = pins.remove(&id).unwrap_or_default();
        if f.nets != nets {
            log.push(format!("{} nets updated", f.designator));
            f.nets = nets;
        }
    }
    let mut right = 0;
    for d in &board.outline {
        match &d.kind {
            DrawingKind::Seg(Seg::Line { a, b }) => right = right.max(a.x.0).max(b.x.0),
            DrawingKind::Seg(Seg::Arc { a, mid, b }) => {
                right = right.max(a.x.0).max(mid.x.0).max(b.x.0)
            }
            DrawingKind::Circle { c, r } => right = right.max(c.x.0 + r.0),
            DrawingKind::Poly(q) => {
                right = q.outer.iter().map(|q| q.x.0).fold(right, i64::max);
            }
            DrawingKind::Text { .. } => {}
        }
    }
    for f in board.footprints.values() {
        for q in &f.footprint.pads {
            let at = place(q.at, f.at, f.rot, f.back);
            right = right.max(at.x.0 + q.size.x.0.max(q.size.y.0) / 2);
        }
    }
    const GAP: i64 = 2_000_000;
    let (mut x, mut y, mut col) = (right + GAP, 0, 0);
    for (id, (designator, footprint)) in want {
        let (lo, hi) = bounds(&footprint);
        let (w, h) = (hi.x.0 - lo.x.0, hi.y.0 - lo.y.0);
        if y > 0 && y + h > 40_000_000 {
            (x, y, col) = (x + col + GAP, 0, 0);
        }
        log.push(format!("{designator} added"));
        board.footprints.insert(
            FootprintId::new(),
            Placed {
                symbol: Some(id),
                designator,
                footprint,
                at: Pt::new(x - lo.x.0, y - lo.y.0),
                rot: Angle(0),
                back: false,
                locked: false,
                nets: pins.remove(&id).unwrap_or_default(),
                not_fitted: false,
                value: String::new(),
            },
        );
        y += h + GAP;
        col = col.max(w);
    }
    peers::forget(p, &gone, &mut log);
    relabel(p, &before, &mut log);
    let kept = p.board.iter().flat_map(|b| &b.footprints);
    let kept: BTreeSet<NetName> = kept
        .flat_map(|(id, f)| f.nets.iter().map(move |(pad, n)| ((*id, pad.clone()), n)))
        .filter(|x| before.contains_key(&x.0))
        .map(|x| x.1.clone())
        .collect();
    peers::follow(p, &nets, &kept, &mut log);
    log
}
