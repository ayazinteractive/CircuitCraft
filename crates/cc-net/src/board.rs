use crate::{Dsu, extract};
use cc_geom::{dist, dist_seg_seg, in_ring, place};
use cc_model::*;
use std::collections::{BTreeMap, HashMap};

/// Piece of copper: thickened lines or a fill.
struct Copper<'a> {
    segs: Vec<(Pt, Pt)>,
    r: f64,
    layers: (u16, u16),
    fill: Option<&'a Poly>,
}

fn touches(a: &Copper, b: &Copper) -> bool {
    let inside = |f: &Copper, o: &Copper| {
        f.fill.is_some_and(|p| {
            o.segs
                .iter()
                .any(|s| in_ring(s.0, &p.outer) && !p.holes.iter().any(|h| in_ring(s.0, h)))
        })
    };
    a.layers.0 <= b.layers.1
        && b.layers.0 <= a.layers.1
        && (a.segs.iter().any(|s| {
            b.segs
                .iter()
                .any(|t| dist_seg_seg(s.0, s.1, t.0, t.1) <= a.r + b.r)
        }) || inside(a, b)
            || inside(b, a))
}

fn ring(p: &[Pt]) -> impl Iterator<Item = (Pt, Pt)> + '_ {
    p.iter().copied().zip(p.iter().copied().cycle().skip(1))
}

fn pad_copper(f: &Placed, pad: &Pad) -> Vec<Copper<'static>> {
    // shortcut: a pad counts as a capsule, so rectangle corners stick out; use polygon distance when the exact shape matters
    let (w, h) = (pad.size.x.0, pad.size.y.0);
    let (r, d) = (w.min(h) / 2, (w - h).abs() / 2);
    let e = if w > h { Pt::new(d, 0) } else { Pt::new(0, d) };
    let world = |q| place(place(q, pad.at, pad.rot, false), f.at, f.rot, f.back);
    let seg = (world(Pt::default() - e), world(e));
    let on = |layers| Copper {
        segs: vec![seg],
        r: r as f64,
        layers,
        fill: None,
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
    Copper {
        segs: match t.seg {
            Seg::Line { a, b } => vec![(a, b)],
            Seg::Arc { a, mid, b } => vec![(a, mid), (mid, b)],
        },
        r: t.width.0 as f64 / 2.0,
        layers: (t.layer.0, t.layer.0),
        fill: None,
    }
}
fn via_copper(v: &Via) -> Copper<'static> {
    Copper {
        segs: vec![(v.at, v.at)],
        r: v.size.0 as f64 / 2.0,
        layers: (v.from.0.min(v.to.0), v.from.0.max(v.to.0)),
        fill: None,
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
                    fill: Some(p),
                });
            }
        }
    }
    let mut out = Vec::new();
    for (net, items) in nets {
        let mut dsu = Dsu::new(items.len());
        for i in 0..items.len() {
            for j in 0..i {
                if touches(&items[i], &items[j]) {
                    dsu.union(i, j);
                }
            }
        }
        let anchors: Vec<(usize, Pt)> = items
            .iter()
            .enumerate()
            .flat_map(|(i, c)| {
                // Pads and vias connect at the centre, tracks and fills at their corners.
                let pts: Vec<Pt> = match c.segs.as_slice() {
                    [(a, b)] if c.layers.0 != c.layers.1 || a == b => vec![mid(*a, *b)],
                    s => s.iter().flat_map(|s| [s.0, s.1]).collect(),
                };
                pts.into_iter().map(move |p| (i, p))
            })
            .collect();
        // shortcut: O(n^2) candidates per net, needs a spatial index for nets with thousands of pieces
        let mut edges = Vec::new();
        for (k, &(i, p)) in anchors.iter().enumerate() {
            for &(j, q) in &anchors[..k] {
                if dsu.find(i) != dsu.find(j) {
                    edges.push((dist(p, q), j, i, q, p));
                }
            }
        }
        edges.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, i, j, p, q) in edges {
            if dsu.union(i, j) {
                out.push((net.clone(), p, q));
            }
        }
    }
    out
}
fn mid(a: Pt, b: Pt) -> Pt {
    Pt::new((a.x.0 + b.x.0) / 2, (a.y.0 + b.y.0) / 2)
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
        let mut dsu = Dsu::new(items.len());
        for i in 0..items.len() {
            for j in 0..i {
                if touches(&items[i].1, &items[j].1) {
                    dsu.union(i, j);
                }
            }
        }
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
    let mut pins: HashMap<SymbolId, BTreeMap<String, NetName>> = HashMap::new();
    for net in extract(p).0 {
        for (_, r) in net.pins {
            pins.entry(r.symbol)
                .or_default()
                .insert(r.pin, net.name.clone());
        }
    }
    let mut want: BTreeMap<SymbolId, (String, Footprint)> = BTreeMap::new();
    for (&id, s) in p.sheets.values().flat_map(|s| &s.symbols) {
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
    board.footprints.retain(|_, f| {
        let keep = f.symbol.is_none_or(|s| want.contains_key(&s));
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
        if f.footprint.name != fp.name {
            log.push(format!("{} footprint changed to {}", f.designator, fp.name));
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
            },
        );
        y += h + GAP;
        col = col.max(w);
    }
    relabel(p, &before, &mut log);
    log
}
