//! Finds a way for a wire on a sheet: along the axes, with few corners, around bodies, and touching nothing on the way
//! that would connect. What connects is the rule of `extract`.
use crate::{pin_at, points_inside};
use cc_geom::place;
use cc_model::*;
use std::collections::{BTreeSet, BinaryHeap};

/// 50 mil, the grid of a schematic.
const GRID: i64 = 1_270_000;
/// More lines than this in one direction are not searched.
const LINES: i64 = 240;
const CORNER: i64 = 4 * GRID;
const CROSSING: i64 = 2 * GRID;
/// For a step along a pin or the edge of a body.
const CLOSE: i64 = 2 * GRID;

/// Two corners of a box.
type Area = (Pt, Pt);
fn around(points: impl IntoIterator<Item = Pt>) -> Option<Area> {
    points.into_iter().map(|q| (q, q)).reduce(|a, b| {
        let lo = Pt {
            x: a.0.x.min(b.0.x),
            y: a.0.y.min(b.0.y),
        };
        let hi = Pt {
            x: a.1.x.max(b.1.x),
            y: a.1.y.max(b.1.y),
        };
        (lo, hi)
    })
}
/// The box around the body of a symbol, without the lines of its pins; `None` for one that is only pins, such as ground.
fn body(p: &Project, y: &Symbol) -> Option<Area> {
    let part = p.shown_part(y)?;
    if crate::is_port(&part) {
        return None;
    }
    let pin = |q: &Pt| part.pins.iter().any(|n| n.at == *q);
    let mut at = Vec::new();
    for d in &part.drawings {
        match &d.kind {
            DrawingKind::Seg(Seg::Line { a, b }) if pin(a) || pin(b) => {}
            DrawingKind::Seg(Seg::Line { a, b }) => at.extend([*a, *b]),
            DrawingKind::Seg(Seg::Arc { a, mid, b }) => at.extend([*a, *mid, *b]),
            DrawingKind::Circle { c, r } => {
                let r = Pt { x: *r, y: *r };
                at.extend([*c - r, *c + r]);
            }
            DrawingKind::Poly(q) => at.extend(&q.outer),
            DrawingKind::Text { .. } => {}
        }
    }
    around(at.into_iter().map(|q| place(q, y.at, y.rot, y.mirror)))
}
/// Does the straight piece go through the inside of the box?
fn through(a: Pt, b: Pt, (lo, hi): Area) -> bool {
    a.x.min(b.x) < hi.x && a.x.max(b.x) > lo.x && a.y.min(b.y) < hi.y && a.y.max(b.y) > lo.y
}
/// The bodies of a sheet and the boxes of its child sheets: no wire belongs there.
pub fn bodies(p: &Project, sheet: SheetId) -> Vec<Area> {
    let Some(s) = p.sheets.get(&sheet) else {
        return Vec::new();
    };
    let own = s.symbols.values().filter_map(|y| body(p, y));
    let boxes = s.children.iter().map(|c| (c.at, c.at + c.size));
    own.chain(boxes).collect()
}
/// How many of the bodies the wire is drawn through.
pub fn bodies_crossed(bodies: &[Area], path: &[Pt]) -> usize {
    let hit = |r: &&Area| path.windows(2).any(|w| through(w[0], w[1], **r));
    bodies.iter().filter(hit).count()
}
/// The way from `a` to `b`. `skip`: wires that are not there, such as the one that is drawn again. `None`: there is no
/// way near by, or the points are too far apart to look for one.
pub fn route_wire(
    p: &Project,
    sheet: SheetId,
    a: Pt,
    b: Pt,
    skip: &BTreeSet<WireId>,
) -> Option<Vec<Pt>> {
    let s = p.sheets.get(&sheet)?;
    if a == b {
        return None;
    }
    let bodies = bodies(p, sheet);
    // The window grows by the bodies that reach into it, so there is a way around each of them.
    let room = Pt::new(4 * GRID, 4 * GRID);
    let (mut lo, mut hi) = around([a, b])?;
    for _ in 0..3 {
        let near = |r: &&Area| through(lo - room, hi + room, **r);
        let own = bodies.iter().filter(near).flat_map(|r| [r.0, r.1]);
        (lo, hi) = around(own.chain([lo, hi]))?;
    }
    (lo, hi) = (lo - room, hi + room);
    // Lines on the grid of `a`, and those through `b`.
    let lines = |from: i64, to: i64, lo: i64, hi: i64| -> Option<Vec<i64>> {
        let (first, last) = ((lo - from).div_euclid(GRID), (hi - from).div_euclid(GRID));
        if last - first > LINES {
            return None;
        }
        let mut all: Vec<i64> = (first..=last).map(|i| from + i * GRID).collect();
        all.push(to);
        all.sort_unstable();
        all.dedup();
        Some(all)
    };
    let xs = lines(a.x.0, b.x.0, lo.x.0, hi.x.0)?;
    let ys = lines(a.y.0, b.y.0, lo.y.0, hi.y.0)?;
    let w = xs.len();
    let count = w * ys.len();
    let node = |q: Pt| Some(ys.binary_search(&q.y.0).ok()? * w + xs.binary_search(&q.x.0).ok()?);
    let point = |i: usize| Pt::new(xs[i % w], ys[i / w]);
    // Of every node: the price of the step to the right and down, `None` where it is closed.
    let mut step: [Vec<Option<i64>>; 2] = [vec![Some(0); count], vec![Some(0); count]];
    let (mut closed, mut no_corner) = (vec![false; count], vec![false; count]);
    // The lines that a range of coordinates covers.
    let span = |list: &[i64], lo: i64, hi: i64| {
        list.partition_point(|v| *v < lo)..list.partition_point(|v| *v <= hi)
    };
    for r in &bodies {
        let xr = span(&xs, r.0.x.0 - GRID, r.1.x.0);
        for j in span(&ys, r.0.y.0 - GRID, r.1.y.0) {
            for i in xr.clone() {
                let k = j * w + i;
                for (dir, next) in [(0, (i + 1 < w).then_some(k + 1)), (1, Some(k + w))] {
                    let Some(next) = next.filter(|n| *n < count) else {
                        continue;
                    };
                    let (q, z) = (point(k), point(next));
                    let one = Pt::new(1, 1);
                    let cost = &mut step[dir][k];
                    if through(q, z, *r) {
                        *cost = None;
                    } else if through(q, z, (r.0 - one, r.1 + one)) {
                        *cost = cost.map(|c| c + CLOSE);
                    }
                }
            }
        }
    }
    // Points that would connect if the wire went over them.
    let pins = s.symbols.values().flat_map(|y| {
        let part = p.shown_part(y);
        let all = part.iter().flat_map(|x| &x.pins);
        all.map(|n| pin_at(y, n)).collect::<Vec<_>>()
    });
    let wires = || {
        s.wires
            .iter()
            .filter(|x| !skip.contains(x.0))
            .map(|x| &x.1.path)
    };
    let ports = s.children.iter().flat_map(|c| c.ports.iter().map(|x| x.1));
    let marks = s.junctions.iter().chain(&s.no_connects).copied();
    let points = pins
        .chain(ports)
        .chain(marks)
        .chain(wires().flatten().copied());
    for q in points.filter(|q| *q != a && *q != b) {
        if q.x.0 < xs[0] || q.y.0 < ys[0] {
            continue;
        }
        let i = xs.partition_point(|v| *v <= q.x.0) - 1;
        let j = ys.partition_point(|v| *v <= q.y.0) - 1;
        let k = j * w + i;
        match (xs[i] == q.x.0, ys[j] == q.y.0) {
            (true, true) => closed[k] = true,
            (false, true) => step[0][k] = None,
            (true, false) => step[1][k] = None,
            (false, false) => {}
        }
    }
    for q in wires().flat_map(|w| w.windows(2)) {
        let (q, z) = (q[0].min(q[1]), q[0].max(q[1]));
        let (xr, yr) = (
            span(&xs, q.x.0, z.x.0),
            span(&ys, q.y.0.min(z.y.0), q.y.0.max(z.y.0)),
        );
        // Along a wire is no way; over it is one, but no corner may lie on it.
        let dir = usize::from(q.x == z.x);
        if q.x != z.x && q.y != z.y {
            let all: Vec<Pt> = yr
                .flat_map(|j| xr.clone().map(move |i| j * w + i))
                .map(point)
                .collect();
            points_inside(all.into_iter(), &[(q, z, 0)], |q, _| {
                if let Some(k) = node(q) {
                    no_corner[k] = true;
                }
            });
            continue;
        }
        for j in yr {
            for i in xr.clone() {
                let k = j * w + i;
                no_corner[k] = true;
                step[dir][k] = if point(k) == z { step[dir][k] } else { None };
            }
        }
    }
    let (from, to) = (node(a)?, node(b)?);
    let guess = |k: usize| {
        let d = b - point(k);
        d.x.0.abs() + d.y.0.abs()
    };
    // States are a node and the direction of the last step.
    let mut best = vec![i64::MAX; 2 * count];
    let mut back = vec![usize::MAX; 2 * count];
    let mut open = BinaryHeap::new();
    for dir in 0..2 {
        best[2 * from + dir] = 0;
        open.push((std::cmp::Reverse(guess(from)), 2 * from + dir));
    }
    let mut end = None;
    while let Some((std::cmp::Reverse(total), state)) = open.pop() {
        let (k, came) = (state / 2, state % 2);
        let cost = best[state];
        if total > cost + guess(k) {
            continue;
        }
        if k == to {
            end = Some(state);
            break;
        }
        let (i, j) = (k % w, k / w);
        let ways = [
            (0, k, (i + 1 < w).then_some(k + 1)),
            (0, k.wrapping_sub(1), (i > 0).then(|| k - 1)),
            (1, k, (j + 1 < ys.len()).then_some(k + w)),
            (1, k.wrapping_sub(w), (j > 0).then(|| k - w)),
        ];
        for (dir, edge, next) in ways {
            let Some(next) = next else { continue };
            let Some(Some(extra)) = step[dir].get(edge).copied() else {
                continue;
            };
            if closed[next] || (dir != came && k != from && no_corner[k]) {
                continue;
            }
            let d = point(next) - point(k);
            let mut cost = cost + extra + d.x.0.abs() + d.y.0.abs();
            if dir != came {
                cost += CORNER;
            }
            // Of two equal ways the one that starts across.
            if k == from {
                cost += dir as i64;
            }
            if no_corner[next] && next != to {
                cost += CROSSING;
            }
            let state2 = 2 * next + dir;
            if cost < best[state2] {
                (best[state2], back[state2]) = (cost, state);
                open.push((std::cmp::Reverse(cost + guess(next)), state2));
            }
        }
    }
    let mut state = end?;
    let mut path = vec![b];
    while state / 2 != from {
        let before = back[state];
        // Only corners stay.
        if state % 2 != before % 2 && before / 2 != from {
            path.push(point(before / 2));
        }
        state = before;
    }
    path.push(a);
    path.reverse();
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wire_goes_around_everything_and_touches_nothing() {
        let mut seed = 3u64;
        let mut random = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) % n) as i64
        };
        let base = samples::divider();
        let y = base
            .symbols()
            .find(|x| x.1.designator == "R1")
            .map(|x| x.1.clone());
        let y = y.unwrap();
        let at = |x: i64, y: i64| Pt::new(x * GRID, y * GRID);
        let (mut found, mut straight) = (0, 0);
        for round in 0..300 {
            let mut p = base.clone();
            let root = p.root;
            let s = p.sheets.get_mut(&root).unwrap();
            (s.symbols, s.wires, s.junctions) = Default::default();
            for i in 0..12 {
                let z = Symbol {
                    designator: format!("R{i}"),
                    at: at(random(60), random(40)),
                    rot: Angle(90_000 * random(4) as i32),
                    ..y.clone()
                };
                s.symbols.insert(SymbolId(i), z);
            }
            for i in 0..6 {
                let (a, b) = (at(random(60), random(40)), at(random(60), random(40)));
                let path = vec![a, Pt { x: b.x, y: a.y }, b];
                let w = Wire {
                    path,
                    from: None,
                    to: None,
                    net_name: None,
                };
                s.wires.insert(WireId(i), w);
            }
            let before = crate::extract(&p).0;
            let pins: Vec<Pt> = p.sheets[&root]
                .symbols
                .values()
                .flat_map(|y| {
                    let part = p.shown_part(y).unwrap().into_owned();
                    part.pins.iter().map(|n| pin_at(y, n)).collect::<Vec<_>>()
                })
                .collect();
            let (a, b) = (pins[0], pins[5]);
            let Some(path) = route_wire(&p, root, a, b, &BTreeSet::new()) else {
                continue;
            };
            found += 1;
            straight += usize::from(path.len() <= 3);
            assert_eq!((path[0], path[path.len() - 1]), (a, b));
            assert!(
                path.windows(2)
                    .all(|w| (w[0].x == w[1].x) != (w[0].y == w[1].y))
            );
            assert_eq!(
                bodies_crossed(&bodies(&p, root), &path),
                0,
                "round {round}: {path:?}"
            );
            // Exactly the two nets at its ends are joined.
            let w = Wire {
                path,
                from: None,
                to: None,
                net_name: None,
            };
            p.sheets.get_mut(&root).unwrap().wires.insert(WireId(99), w);
            let after = crate::extract(&p).0;
            let of = |nets: &[crate::Net], q: Pt| -> BTreeSet<PinRef> {
                let i = pins.iter().position(|x| *x == q).unwrap() as u128;
                let pin = ["1", "2"][i as usize % 2];
                let r = PinRef {
                    symbol: SymbolId(i / 2),
                    pin: pin.into(),
                };
                let n = nets
                    .iter()
                    .find(|n| n.pins.iter().any(|x| x.1 == r))
                    .unwrap();
                n.pins.iter().map(|x| x.1.clone()).collect()
            };
            let mut both = of(&before, a);
            both.extend(of(&before, b));
            assert_eq!(of(&after, a), both, "round {round}");
        }
        assert!(found > 200 && straight > 20, "{found} {straight}");
    }
}
