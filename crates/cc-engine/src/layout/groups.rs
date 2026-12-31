//! Parts sorted the way the schematic groups them, and put beside the board.
use super::{courtyard, edges, world};
use cc_geom::{dist, place};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A part with many pins and the small parts that belong to it, sorted by name.
pub struct Group {
    pub parts: Vec<FootprintId>,
    pub anchor: Option<FootprintId>,
}
/// The letters of a designator, and its number: "R2" comes before "R10".
fn name(f: &Placed) -> (String, u64) {
    let d = f.designator.as_str();
    let stem = d.trim_end_matches(|c: char| c.is_ascii_digit());
    (stem.into(), d[stem.len()..].parse().unwrap_or(0))
}
pub fn is_connector(f: &Placed) -> bool {
    let (stem, _) = name(f);
    ["J", "P", "CN", "CON"].contains(&stem.as_str()) || stem.starts_with("J_")
}
/// Every part of the board, in the order of the schematic.
pub fn groups(p: &Project) -> Vec<Group> {
    let p = &*p.expanded();
    let Some(b) = &p.board else { return Vec::new() };
    let mut rank: HashMap<SheetId, usize> = HashMap::new();
    let mut todo: Vec<SheetId> = p.sheets.keys().rev().copied().chain([p.root]).collect();
    while let Some(id) = todo.pop() {
        let n = rank.len();
        if let Some(s) = p.sheets.get(&id)
            && let std::collections::hash_map::Entry::Vacant(e) = rank.entry(id)
        {
            e.insert(n);
            todo.extend(s.children.iter().rev().map(|c| c.sheet));
        }
    }
    let mut spot: HashMap<SymbolId, (usize, Pt)> = HashMap::new();
    for (k, s) in &p.sheets {
        spot.extend(s.symbols.iter().map(|(id, y)| (*id, (rank[k], y.at))));
    }
    let mut users: HashMap<&NetName, usize> = HashMap::new();
    for f in b.footprints.values() {
        for n in f.nets.values().collect::<BTreeSet<_>>() {
            *users.entry(n).or_default() += 1;
        }
    }
    let at = |f: &Placed| f.symbol.and_then(|s| spot.get(&s)).copied();
    let pins = |f: &Placed| {
        let all = f.footprint.pads.iter().map(|p| p.number.as_str());
        all.filter(|n| !n.is_empty()).collect::<BTreeSet<_>>().len()
    };
    let big = |f: &Placed| pins(f) > 2 || is_connector(f);
    let anchors: Vec<(FootprintId, &Placed, usize, Pt)> = (b.footprints.iter())
        .filter(|(_, f)| big(f))
        .filter_map(|(id, f)| at(f).map(|(sheet, q)| (*id, f, sheet, q)))
        .collect();
    // Sheet, place of the anchor on it, and the anchor; what has no symbol comes last.
    type Key = (usize, Option<(Nm, Nm)>, Option<FootprintId>);
    type Member = (bool, (String, u64), FootprintId);
    let mut out: BTreeMap<Key, Vec<Member>> = BTreeMap::new();
    for (id, f) in &b.footprints {
        let Some((sheet, q)) = at(f) else {
            let key = (usize::MAX, None, None);
            out.entry(key).or_default().push((true, name(f), *id));
            continue;
        };
        let own: BTreeSet<&NetName> = f.nets.values().filter(|n| users[n] <= 4).collect();
        let far = |x: &(FootprintId, &Placed, usize, Pt)| {
            let shared = x.1.nets.values().collect::<BTreeSet<_>>();
            let shared = own.intersection(&shared).count() as f64;
            dist(q, x.3) / (1.0 + 2.0 * shared)
        };
        // A capacitor on a supply shared by many parts says nothing with its nets: it belongs to an IC on that supply.
        let feeds = |x: &(FootprintId, &Placed, usize, Pt)| {
            let has = |n: &NetName| x.1.nets.values().any(|m| m == n);
            own.is_empty() && !is_connector(x.1) && f.nets.values().all(has)
        };
        let near = |x: &(FootprintId, &Placed, usize, Pt)| (!feeds(x), far(x));
        let owner = if big(f) {
            Some((*id, q))
        } else {
            (anchors.iter().filter(|x| x.2 == sheet))
                .min_by(|x, y| {
                    let (x, y) = (near(x), near(y));
                    x.0.cmp(&y.0).then(x.1.total_cmp(&y.1))
                })
                .map(|x| (x.0, x.3))
        };
        let key = (sheet, owner.map(|o| (o.1.y, o.1.x)), owner.map(|o| o.0));
        let first = owner.is_some_and(|o| o.0 == *id);
        out.entry(key).or_default().push((!first, name(f), *id));
    }
    out.into_iter()
        .map(|((.., anchor), mut v)| {
            v.sort();
            Group {
                parts: v.into_iter().map(|x| x.2).collect(),
                anchor,
            }
        })
        .collect()
}

/// Puts `ids` to the right of everything else, group by group, without overlaps. A board without an edge yet will get
/// one that starts at the origin and goes right, so there they go to the left of it.
pub fn arrange(groups: Vec<Vec<FootprintId>>, b: &mut Board, ids: &[FootprintId]) {
    const GAP: i64 = 500_000;
    const GROUP_GAP: i64 = 3_000_000;
    const GRID: i64 = 100_000;
    let wanted: BTreeSet<FootprintId> = ids.iter().copied().collect();
    let edge = edges(b);
    let on_edge = edge.iter().flat_map(|e| [e.0, e.1]);
    let others = b.footprints.iter().filter(|x| !wanted.contains(x.0));
    let others: Vec<Pt> = others.flat_map(|x| <[Pt; 2]>::from(world(x.1))).collect();
    let right = on_edge.clone().chain(others).map(|q| q.x.0).max();
    let top = on_edge.clone().map(|q| q.y.0).min().unwrap_or(0);
    let low = on_edge.map(|q| q.y.0).max().unwrap_or(0);
    let size = |b: &Board, id: &FootprintId| {
        let r = b.footprints.get(id).map(world).unwrap_or_default();
        (r.1.x.0 - r.0.x.0, r.1.y.0 - r.0.y.0)
    };
    // Each group as offsets of its boxes: the anchor on the left, columns of small parts beside it.
    type Block = (i64, i64, Vec<(FootprintId, Pt)>);
    let mut blocks: Vec<Block> = Vec::new();
    for g in groups {
        let g: Vec<_> = g.into_iter().filter(|id| wanted.contains(id)).collect();
        let sizes: Vec<_> = g.iter().map(|id| size(b, id)).collect();
        let room = |s: &(i64, i64)| (s.0 + GAP) as f64 * (s.1 + GAP) as f64;
        let area: f64 = sizes.iter().map(room).sum();
        let tall = sizes.iter().map(|s| s.1).max().unwrap_or(0);
        let tall = tall.max(area.sqrt() as i64);
        let (mut x, mut y, mut wide, mut most) = (0, 0, 0, 0);
        let mut spots = Vec::new();
        for (id, (w, h)) in g.into_iter().zip(sizes) {
            if y > 0 && y + h > tall {
                (x, y, wide) = (x + wide + GAP, 0, 0);
            }
            spots.push((id, Pt::new(x, y)));
            wide = wide.max(w);
            y += h + GAP;
            most = most.max(y - GAP);
        }
        if !spots.is_empty() {
            blocks.push((x + wide, most, spots));
        }
    }
    let area: f64 = (blocks.iter())
        .map(|k| (k.0 + GROUP_GAP) as f64 * (k.1 + GROUP_GAP) as f64)
        .sum();
    // Hundreds of parts make a square, not a strip that leaves the drawing area.
    let tall = (low - top).max(40_000_000).max(area.sqrt() as i64);
    let (mut x, mut y, mut wide) = (right.unwrap_or(0) + 2 * GROUP_GAP, 0, 0);
    for (w, h, spots) in blocks {
        if y > 0 && y + h > tall {
            (x, y, wide) = (x + wide + GROUP_GAP, 0, 0);
        }
        for (id, off) in spots {
            let Some(f) = b.footprints.get_mut(&id) else {
                continue;
            };
            let by = Pt::new(x, top + y) + off - world(f).0;
            let up = |v: i64| (v + GRID - 1).div_euclid(GRID) * GRID;
            f.at = Pt::new(up(f.at.x.0 + by.x.0), up(f.at.y.0 + by.y.0));
        }
        wide = wide.max(w);
        y += h + GROUP_GAP;
    }
    if edge.is_empty() && wanted.len() == b.footprints.len() {
        let by = x + wide + 2 * GROUP_GAP;
        let by = (by + GRID - 1).div_euclid(GRID) * GRID;
        for f in b.footprints.values_mut() {
            f.at.x.0 -= by;
        }
    }
}
/// Turned by a quarter: the courtyard and pads around the origin.
pub fn turned(f: &Placed, turns: i32) -> (Pt, Pt) {
    let (lo, hi) = courtyard(&f.footprint);
    let v = [lo, Pt { x: hi.x, y: lo.y }, hi, Pt { x: lo.x, y: hi.y }];
    let rot = Angle(f.rot.0.rem_euclid(360_000) + turns * 90_000);
    super::bounds(v.map(|q| place(q, Pt::default(), rot, f.back))).unwrap_or_default()
}
