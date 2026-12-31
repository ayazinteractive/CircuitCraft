//! Tidying a part of a sheet: what nearly lines up lines up, gaps get even, wires get straight. The nets stay.
use super::*;
use crate::run::{GRID, elbow};

/// Parts this close to one line belong on it.
const NEAR: i64 = 3 * GRID;

type Axis = fn(Pt) -> i64;
/// Items that are on one line or nearly, each with where it is.
fn lines(items: &[(Item, Pt)], axis: Axis) -> Vec<Vec<(Item, Pt)>> {
    let mut all = items.to_vec();
    all.sort_by_key(|x| axis(x.1));
    let mut out: Vec<Vec<(Item, Pt)>> = Vec::new();
    for x in all {
        match out.last_mut() {
            Some(g) if axis(x.1) - axis(g[0].1) <= NEAR => g.push(x),
            _ => out.push(vec![x]),
        }
    }
    out
}
/// Symbols and sheet boxes of the selection with their places.
fn places(p: &Project, sheet: SheetId, on: &shift::Picked) -> Vec<(Item, Pt)> {
    let Some(s) = p.sheets.get(&sheet) else {
        return Vec::new();
    };
    let symbols = s.symbols.iter().filter(|x| on.symbols.contains(x.0));
    let boxes = s.children.iter().filter(|c| on.boxes.contains(&c.sheet));
    symbols
        .map(|(k, y)| (Item::Symbol(sheet, *k), y.at))
        .chain(boxes.map(|c| (Item::Sheet(sheet, c.sheet), c.at)))
        .collect()
}
pub fn tidy(next: &mut Arc<Project>, q: Items) -> Res<Value> {
    let sel = Selection::new(next, &q.items)?;
    let (Some((&sheet, on)), 1) = (sel.sheets.first_key_value(), sel.spaces()) else {
        return Err(bad("items", "Give items of one sheet"));
    };
    sheet_mut(Arc::make_mut(next), Some(sheet))?;
    let start = places(next, sheet, on);
    let axes: [Axis; 2] = [|q| q.y.0, |q| q.x.0];
    for (n, axis) in axes.into_iter().enumerate() {
        for line in lines(&places(next, sheet, on), axis) {
            let mut count: BTreeMap<i64, usize> = BTreeMap::new();
            for x in &line {
                *count.entry(axis(x.1)).or_default() += 1;
            }
            // Where most of them are; of equally many the middle one.
            let most = count.values().copied().max().unwrap_or(0);
            let best: Vec<i64> = count
                .into_iter()
                .filter(|x| x.1 == most)
                .map(|x| x.0)
                .collect();
            let Some(to) = best.get(best.len() / 2).filter(|_| line.len() > 1) else {
                continue;
            };
            let to = shift::snap(*to);
            for (item, at) in line {
                let by = to - axis(at);
                let by = if n == 0 {
                    Pt::new(0, by)
                } else {
                    Pt::new(by, 0)
                };
                // One that cannot go there without touching another net stays.
                let _ = shift::shift(next, &[(vec![item], by)]);
            }
        }
    }
    let now = places(next, sheet, on);
    for (n, axis) in axes.into_iter().enumerate() {
        let other = axes[1 - n];
        let columns = lines(&now, other);
        let alone = |x: &(Item, Pt)| columns.iter().any(|c| c.len() == 1 && c[0].0 == x.0);
        for line in lines(&now, axis) {
            // Two rows of parts below each other keep their columns.
            if line.len() < 3 || !line.iter().all(alone) {
                continue;
            }
            let how = if n == 0 {
                How::DistributeX
            } else {
                How::DistributeY
            };
            let items = line.into_iter().map(|x| x.0).collect();
            let mut trial = next.clone();
            if align(&mut trial, Align { items, how }).is_ok() {
                *next = trial;
            }
        }
    }
    let end = places(next, sheet, on);
    let moved = start.iter().zip(&end).filter(|(a, b)| a.1 != b.1).count();
    // The wires of the selection, and those that hang on it.
    let mut spots: BTreeSet<Pt> = (crate::run::pins(next, sheet).into_iter())
        .filter(|x| on.symbols.contains(&x.0.symbol))
        .map(|x| x.1)
        .collect();
    let s = &next.sheets[&sheet];
    let boxes = s.children.iter().filter(|c| on.boxes.contains(&c.sheet));
    spots.extend(boxes.flat_map(|c| c.ports.iter().map(|x| x.1)));
    let hangs = |w: &Wire| {
        [w.path.first(), w.path.last()]
            .into_iter()
            .flatten()
            .any(|q| spots.contains(q))
    };
    let wires: Vec<WireId> = (s.wires.iter())
        .filter(|(k, w)| on.wires.contains(k) || hangs(w))
        .map(|x| *x.0)
        .collect();
    let bodies = cc_net::bodies(next, sheet);
    let length = |path: &[Pt]| -> i64 {
        let one = |w: &[Pt]| (w[1].x.0 - w[0].x.0).abs() + (w[1].y.0 - w[0].y.0).abs();
        path.windows(2).map(one).sum()
    };
    let slopes = |path: &[Pt]| {
        path.windows(2)
            .filter(|w| w[0].x != w[1].x && w[0].y != w[1].y)
            .count()
    };
    let price = |path: &[Pt]| {
        let crossed = cc_net::bodies_crossed(&bodies, path);
        (crossed, slopes(path), path.len(), length(path))
    };
    let mut straightened = 0;
    for id in wires {
        let old = next.sheets[&sheet].wires[&id].path.clone();
        let (Some(a), Some(b)) = (old.first(), old.last()) else {
            continue;
        };
        let short = elbow(next, sheet, *a, *b, Some((id, &old)));
        let around = cc_net::route_wire(next, sheet, *a, *b, &[id].into());
        let mut ways: Vec<Vec<Pt>> = around.into_iter().chain([short]).collect();
        ways.retain(|w| w.len() > 1 && price(w) < price(&old));
        ways.sort_by_key(|w| price(w));
        for path in ways {
            let mut trial = next.clone();
            if let Some(w) = (Arc::make_mut(&mut trial).sheets.get_mut(&sheet))
                .and_then(|s| s.wires.get_mut(&id))
            {
                w.path = path;
            }
            if shift::same_nets(next, &trial).is_ok() {
                *next = trial;
                straightened += 1;
                break;
            }
        }
    }
    Ok(json!({"moved": moved, "wires": straightened}))
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use cc_model::*;
    use serde_json::json;
    use std::collections::BTreeSet;
    const G: i64 = 1_270_000;

    #[test]
    fn a_selection_is_tidied_in_one_step_and_the_nets_stay() {
        let mut seed = 5u64;
        let mut random = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) % n) as i64
        };
        let (mut corners, mut moved) = ((0, 0), 0);
        for round in 0..30 {
            let mut s = Session::new(Project::default());
            let mut ok = |id: &str, v| s.execute(id, &v).unwrap_or_else(|e| panic!("{id}: {e:?}"));
            ok("project.new", json!({}));
            for i in 0..6 {
                let at = Pt::new((20 * i + random(5)) * G, (20 + random(4)) * G);
                ok(
                    "schematic.place",
                    json!({"part": "R", "designator": format!("R{i}"), "at": at, "rot": 90_000}),
                );
            }
            for i in 0..5 {
                let q = json!({"from": format!("R{i}.2"), "to": format!("R{}.1", i + 1)});
                ok("schematic.connect", q);
            }
            let _ = s.execute("schematic.connect", &json!({"from": "R1.1", "to": "R4.2"}));
            let root = s.project().root;
            let pins = |s: &Session| -> BTreeSet<Vec<PinRef>> {
                let nets = cc_net::extract(s.project()).0.into_iter();
                nets.map(|n| {
                    let mut v: Vec<_> = n.pins.into_iter().map(|x| x.1).collect();
                    v.sort();
                    v
                })
                .collect()
            };
            let bends = |s: &Session| -> usize {
                let all = s.project().sheets[&root].wires.values();
                all.map(|w| w.path.len() - 2).sum()
            };
            let crossed = |s: &Session| {
                let bodies = cc_net::bodies(s.project(), root);
                let all = s.project().sheets[&root].wires.values();
                all.map(|w| cc_net::bodies_crossed(&bodies, &w.path))
                    .sum::<usize>()
            };
            let (before, was, depth) = (pins(&s), bends(&s), s.undo_depth());
            let items: Vec<Item> = s.project().sheets[&root]
                .symbols
                .keys()
                .map(|k| Item::Symbol(root, *k))
                .collect();
            let out = s.execute("edit.tidy", &json!({"items": items})).unwrap();
            moved += out["moved"].as_u64().unwrap();
            assert_eq!(pins(&s), before, "{round}");
            assert!(s.undo_depth() <= depth + 1);
            assert_eq!(crossed(&s), 0, "{round}");
            corners = (corners.0 + was, corners.1 + bends(&s));
        }
        assert!(
            moved > 30 && corners.1 * 2 < corners.0,
            "{moved} {corners:?}"
        );
    }
    #[test]
    fn a_wired_part_is_turned_and_moved_without_a_wire_through_a_body() {
        let mut seed = 9u64;
        let mut random = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) % n) as i64
        };
        let (mut through, mut wires) = (0, 0);
        for _ in 0..40 {
            let mut s = Session::new(Project::default());
            s.execute("project.new", &json!({})).unwrap();
            for i in 0..9 {
                let at = Pt::new((i % 3 * 16 + random(3)) * G, (i / 3 * 16 + random(3)) * G);
                let q = json!({"part": "R", "designator": format!("R{i}"), "at": at, "rot": 90_000 * random(4)});
                s.execute("schematic.place", &q).unwrap();
            }
            for i in 0..8 {
                let q = json!({"from": format!("R{i}.2"), "to": format!("R{}.1", i + 1)});
                let _ = s.execute("schematic.connect", &q);
            }
            let root = s.project().root;
            for _ in 0..6 {
                let name = format!("R{}", random(9));
                let all = &s.project().sheets[&root].symbols;
                let at = all.values().find(|y| y.designator == name).unwrap().at;
                let _ = match random(2) {
                    0 => s.execute("schematic.rotate", &json!({"id": name})),
                    _ => {
                        let to = at + Pt::new((random(7) - 3) * G, (random(7) - 3) * G);
                        s.execute("schematic.move", &json!({"id": name, "to": to}))
                    }
                };
                // Someone else's wire that was there before stays where it is.
                let p = s.project();
                let on = &p.sheets[&root];
                let (_, y) = on.symbols.iter().find(|x| x.1.designator == name).unwrap();
                let part = p.shown_part(y).unwrap();
                let tips = part
                    .pins
                    .iter()
                    .map(|n| cc_geom::place(n.at, y.at, y.rot, y.mirror));
                let tips: Vec<Pt> = tips.collect();
                let bodies = cc_net::bodies(p, root);
                for w in on.wires.values() {
                    let ends = [w.path[0], w.path[w.path.len() - 1]];
                    if ends.iter().any(|q| tips.contains(q)) {
                        wires += 1;
                        let n = cc_net::bodies_crossed(&bodies, &w.path);
                        through += usize::from(n > 0);
                    }
                }
            }
        }
        println!("{through} of {wires}");
        assert!(through * 50 < wires, "{through} of {wires}");
    }
}
