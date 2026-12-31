//! Parts in exact places: arrays, swapping two parts, the grid.
use super::{bring, report};
use crate::Access;
use crate::edit_ops::shift::{Selection, check_locked};
use crate::run::{MAX_POINT, Res, bad, board, board_mut, params, parse};
use cc_geom::place;
use cc_model::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

const MOST: usize = 1000;
params! {
    Grid { columns: usize, rows: Option<usize>, step: Pt }
    Circle { center: Pt, count: Option<usize>, angle: Option<Angle>, turn: Option<bool> }
    ArrayP { items: Vec<Item>, grid: Option<Grid>, circle: Option<Circle>, #[serde(default)] copies: bool }
    SwapP { items: Vec<Item>, tracks: Option<bool> }
    SnapP { items: Vec<Item>, grid: Nm }
}
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>) -> Res<Value> {
    match id {
        "board.swap" => swap(next, parse(v)?),
        "board.snap" => snap(next, parse(v)?),
        _ => array(next, parse(v)?),
    }
}
/// The parts among the items, in the given order.
fn parts(p: &Project, items: &[Item]) -> Res<Vec<FootprintId>> {
    Selection::new(p, items)?;
    check_locked(p, items)?;
    let mut out = Vec::new();
    for i in items {
        match i {
            Item::Footprint(id) if out.contains(id) => {}
            Item::Footprint(id) => out.push(*id),
            _ => return Err(bad("items", "Only parts and holes can be placed this way")),
        }
    }
    Ok(out)
}
fn within(b: &Board) -> Res<()> {
    let ok = |q: Pt| q.x.0.abs() <= MAX_POINT && q.y.0.abs() <= MAX_POINT;
    let all = b.footprints.values().map(|f| f.at);
    if all.chain(b.vias.values().map(|v| v.at)).all(ok) {
        return Ok(());
    }
    Err(bad(
        "items",
        "A place would be more than 1 m from the origin",
    ))
}
/// Tracks follow, and the reply says what the move did.
fn finish(old: &Project, next: &mut Arc<Project>, ids: BTreeSet<FootprintId>) -> Res<Value> {
    within(board(next)?)?;
    let left = bring(old, next)?;
    report(old, next, &ids, left)
}

fn swap(next: &mut Arc<Project>, q: SwapP) -> Res<Value> {
    let ids = parts(next, &q.items)?;
    let [a, z] = ids.as_slice() else {
        return Err(bad("items", "Give exactly two parts"));
    };
    let old = next.clone();
    let spot = |id| {
        let f: Option<&Placed> = old.board.as_ref()?.footprints.get(id);
        f.map(|f| (f.at, f.rot, f.back))
    };
    let b = board_mut(next)?;
    for (id, from) in [(a, z), (z, a)] {
        if let Some((f, at)) = b.footprints.get_mut(id).zip(spot(from)) {
            (f.at, f.rot, f.back) = at;
        }
    }
    let ids: BTreeSet<_> = ids.into_iter().collect();
    if q.tracks.unwrap_or(true) {
        return finish(&old, next, ids);
    }
    let left = super::carry::hanging(board(&old)?, &ids);
    report(&old, next, &ids, left)
}
fn snap(next: &mut Arc<Project>, q: SnapP) -> Res<Value> {
    if !(1..=MAX_POINT).contains(&q.grid.0) {
        return Err(bad("grid", "The grid must be above zero and at most 1 m"));
    }
    let ids = parts(next, &q.items)?;
    let old = next.clone();
    let to = |v: Nm| Nm((v.0 + q.grid.0 / 2).div_euclid(q.grid.0) * q.grid.0);
    let b = board_mut(next)?;
    let mut moved = 0;
    for id in &ids {
        if let Some(f) = b.footprints.get_mut(id) {
            let at = Pt {
                x: to(f.at.x),
                y: to(f.at.y),
            };
            moved += usize::from(at != f.at);
            f.at = at;
        }
    }
    let mut out = finish(&old, next, ids.into_iter().collect())?;
    out["moved"] = json!(moved);
    Ok(out)
}

/// From the first place to every other one: how far, or how much further around the center.
enum Steps {
    By(Vec<Pt>),
    Around(Pt, Vec<Angle>, bool),
}
fn steps(q: &ArrayP, parts: usize) -> Res<Steps> {
    let too_many = |field: &str| bad(field, format!("At most {MOST} places"));
    let only = |field: &str| {
        bad(
            field,
            "Without copies there are as many places as parts; leave it out",
        )
    };
    match (&q.grid, &q.circle) {
        (Some(g), None) => {
            if g.columns < 1 || g.rows == Some(0) {
                return Err(bad("grid", "Use at least one column and one row"));
            }
            let n = match g.rows {
                Some(_) if !q.copies => return Err(only("rows")),
                None if q.copies => return Err(bad("rows", "Copies need the number of rows")),
                Some(r) => r.saturating_mul(g.columns),
                None => parts,
            };
            if n > MOST {
                return Err(too_many("grid"));
            }
            if g.step.x.0 == 0 && g.columns.min(n) > 1 || g.step.y.0 == 0 && n > g.columns {
                return Err(bad("step", "The places would lie on each other"));
            }
            let at = |i: usize| {
                let (c, r) = ((i % g.columns) as i64, (i / g.columns) as i64);
                // Points are within 1 m and there are at most 1000 places.
                Pt::new(g.step.x.0 * c, g.step.y.0 * r)
            };
            Ok(Steps::By((1..n).map(at).collect()))
        }
        (None, Some(c)) => {
            let n = match c.count {
                Some(_) if !q.copies => return Err(only("count")),
                None if q.copies => return Err(bad("count", "Copies need the number of places")),
                Some(n) => n,
                None => parts,
            };
            if n < 2 {
                return Err(bad("circle", "A circle needs at least two places"));
            }
            if n > MOST {
                return Err(too_many("circle"));
            }
            let (whole, over) = match c.angle {
                Some(a) if a.0 == 0 || a.0.abs() > 360_000 => {
                    return Err(bad(
                        "angle",
                        "The angle must not be zero, nor more than 360 degrees either way",
                    ));
                }
                Some(a) if a.0.abs() < 360_000 => (i64::from(a.0), n as i64 - 1),
                Some(a) => (i64::from(a.0), n as i64),
                None => (360_000, n as i64),
            };
            let at = |i: usize| Angle((whole * i as i64 / over).rem_euclid(360_000) as i32);
            let turn = c.turn.unwrap_or(true);
            Ok(Steps::Around(c.center, (1..n).map(at).collect(), turn))
        }
        _ => Err(bad("grid", "Give either grid or circle")),
    }
}
fn array(next: &mut Arc<Project>, q: ArrayP) -> Res<Value> {
    if q.copies {
        return copies(next, q);
    }
    let ids = parts(next, &q.items)?;
    if ids.len() < 2 {
        return Err(bad(
            "items",
            "Give at least two parts, or copies: true to repeat one item",
        ));
    }
    let to = steps(&q, ids.len())?;
    let old = next.clone();
    let b = board_mut(next)?;
    let Some(first) = b.footprints.get(&ids[0]).map(|f| f.at) else {
        return Err(bad("items", "The first part is not on the board"));
    };
    if let Steps::Around(c, ..) = to
        && c == first
    {
        return Err(bad("center", "The first part is on the center"));
    }
    for (i, id) in ids[1..].iter().enumerate() {
        let Some(f) = b.footprints.get_mut(id) else {
            continue;
        };
        match &to {
            Steps::By(v) => f.at = first + v[i],
            Steps::Around(c, v, turn) => {
                f.at = place(first - *c, *c, v[i], false);
                if *turn {
                    f.rot = Angle((f.rot.0.rem_euclid(360_000) + v[i].0) % 360_000);
                }
            }
        }
    }
    finish(&old, next, ids.into_iter().collect())
}
fn copies(next: &mut Arc<Project>, q: ArrayP) -> Res<Value> {
    let on = Selection::new(next, &q.items)?;
    let b = board(next)?;
    if !(on.sheets.is_empty() && on.tracks.is_empty() && on.zones.is_empty())
        || !on.shapes.is_empty()
    {
        return Err(bad("items", "Only vias, holes and parts can be repeated"));
    }
    let linked = |id: &FootprintId| b.footprints.get(id).filter(|f| f.symbol.is_some());
    if let Some(f) = on.footprints.iter().find_map(linked) {
        return Err(bad(
            "items",
            format!(
                "{} belongs to the schematic: add its copies there, then arrange them without copies",
                f.designator
            ),
        ));
    }
    let to = steps(&q, 0)?;
    let old = next.clone();
    let mut new: Vec<Item> = Vec::new();
    let count = match &to {
        Steps::By(v) => v.len(),
        Steps::Around(_, v, _) => v.len(),
    };
    for i in 0..count {
        let by = match &to {
            Steps::By(v) => v[i],
            Steps::Around(..) => Pt::default(),
        };
        let made = crate::run::run(
            "edit.duplicate",
            &json!({"items": q.items, "by": by}),
            next,
            0,
            &Access::default(),
        )?;
        let made: Vec<Item> =
            serde_json::from_value(made["items"].clone()).map_err(crate::run::failed)?;
        if let Steps::Around(c, v, turn) = &to {
            let b = board_mut(next)?;
            for item in &made {
                match item {
                    Item::Footprint(id) => {
                        if let Some(f) = b.footprints.get_mut(id) {
                            f.at = place(f.at - *c, *c, v[i], false);
                            if *turn {
                                f.rot = Angle((f.rot.0.rem_euclid(360_000) + v[i].0) % 360_000);
                            }
                        }
                    }
                    Item::Via(id) => {
                        if let Some(x) = b.vias.get_mut(id) {
                            x.at = place(x.at - *c, *c, v[i], false);
                        }
                    }
                    _ => {}
                }
            }
        }
        new.extend(made);
    }
    within(board(next)?)?;
    let ids = new.iter().filter_map(|i| match i {
        Item::Footprint(id) => Some(*id),
        _ => None,
    });
    let mut out = report(&old, next, &ids.collect(), BTreeSet::new())?;
    out["items"] = json!(new);
    Ok(out)
}
