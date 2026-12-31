//! Tracks and vias that are there already: their properties, and what is connected to them.
use super::report;
use crate::board_ops::known;
use crate::edit_ops::shift::{Selection, bounds, check_locked};
use crate::run::{MAX_POINT, Res, bad, board, board_mut, copper, params};
use cc_model::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

params! {
    SetP { items: Vec<Item>, net: Option<NetName>, width: Option<Nm>, layer: Option<LayerId>, size: Option<Nm>, drill: Option<Nm>, from: Option<LayerId>, to: Option<LayerId>, finish: Option<crate::finish::FinishP> }
    ConnectedP { items: Vec<Item>, #[serde(default)] through_pads: bool }
}
fn chosen(p: &Project, items: &[Item]) -> Res<Selection> {
    let on = Selection::new(p, items)?;
    let other = !on.sheets.is_empty() || !on.footprints.is_empty();
    if other || !on.zones.is_empty() || !on.shapes.is_empty() {
        return Err(bad("items", "Give tracks and vias only"));
    }
    Ok(on)
}
pub fn set(next: &mut Arc<Project>, q: SetP) -> Res<Value> {
    let on = chosen(next, &q.items)?;
    check_locked(next, &q.items)?;
    if let Some(n) = &q.net {
        known(board(next)?, n, "net")?;
    }
    for (field, l) in [("layer", q.layer), ("from", q.from), ("to", q.to)] {
        if let Some(l) = l {
            copper(next, l).map_err(|e| bad(field, e.message))?;
        }
    }
    for (field, v) in [("width", q.width), ("size", q.size), ("drill", q.drill)] {
        if v.is_some_and(|v| v.0 <= 0 || v.0 > MAX_POINT) {
            return Err(bad(field, "It must be above zero and at most 1 m"));
        }
    }
    let nothing = |field: &str, what: &str| bad(field, format!("There is no {what} in the items"));
    for (field, given) in [("width", q.width.is_some()), ("layer", q.layer.is_some())] {
        if given && on.tracks.is_empty() {
            return Err(nothing(field, "track"));
        }
    }
    for (field, given) in [
        ("size", q.size.is_some()),
        ("drill", q.drill.is_some()),
        ("from", q.from.is_some()),
        ("to", q.to.is_some()),
        ("finish", q.finish.is_some()),
    ] {
        if given && on.vias.is_empty() {
            return Err(nothing(field, "via"));
        }
    }
    let old = next.clone();
    let b = board_mut(next)?;
    for (_, t) in b.tracks.iter_mut().filter(|x| on.tracks.contains(x.0)) {
        t.width = q.width.unwrap_or(t.width);
        t.layer = q.layer.unwrap_or(t.layer);
        t.net = q.net.clone().or(t.net.take());
    }
    for (_, v) in b.vias.iter_mut().filter(|x| on.vias.contains(x.0)) {
        v.size = q.size.unwrap_or(v.size);
        v.drill = q.drill.unwrap_or(v.drill);
        let (a, z) = (q.from.unwrap_or(v.from), q.to.unwrap_or(v.to));
        (v.from, v.to) = (a.min(z), a.max(z));
        if let Some(q) = &q.finish {
            q.apply("finish", &mut v.finish)?;
        }
        v.net = q.net.clone().or(v.net.take());
        if v.from == v.to {
            return Err(bad("to", "A via joins two different copper layers"));
        }
        if v.size <= v.drill {
            return Err(bad(
                "size",
                format!(
                    "The size must be above the drill, which is {} mm",
                    v.drill.to_mm()
                ),
            ));
        }
    }
    let mut out = report(&old, next, &BTreeSet::new(), BTreeSet::new())?;
    if let Some(o) = out.as_object_mut() {
        o.remove("left_behind");
        o.remove("overlaps");
    }
    Ok(out)
}

/// One piece of copper alone on a board.
type Piece = (Option<Item>, Board, (Pt, Pt));
/// Tracks and vias joined to the items by touching. Whether two pieces touch is asked of `cc_net`.
pub fn connected(p: &Project, q: &ConnectedP) -> Res<Value> {
    chosen(p, &q.items)?;
    let b = board(p)?;
    let one = NetName("x".into());
    let net_of = |i: &Item| match i {
        Item::Track(id) => b.tracks.get(id).map(|t| t.net.clone()),
        Item::Via(id) => b.vias.get(id).map(|v| v.net.clone()),
        _ => None,
    };
    let nets: Vec<Option<NetName>> = q.items.iter().filter_map(net_of).collect();
    let mut found: BTreeSet<Item> = BTreeSet::new();
    let mut lengths = 0;
    for net in nets
        .iter()
        .enumerate()
        .filter(|(i, n)| !nets[..*i].contains(n))
    {
        let net = net.1;
        let mut rest: Vec<Piece> = Vec::new();
        let mut add = |item: Option<Item>, alone: Board, of: Item| {
            if let Some(r) = bounds(p, &of) {
                rest.push((item, alone, r));
            }
        };
        for (id, t) in b.tracks.iter().filter(|x| x.1.net == *net) {
            let t = Track {
                net: Some(one.clone()),
                ..t.clone()
            };
            let alone = Board {
                tracks: [(*id, t)].into(),
                ..Default::default()
            };
            add(Some(Item::Track(*id)), alone, Item::Track(*id));
        }
        for (id, v) in b.vias.iter().filter(|x| x.1.net == *net) {
            let v = Via {
                net: Some(one.clone()),
                ..v.clone()
            };
            let alone = Board {
                vias: [(*id, v)].into(),
                ..Default::default()
            };
            add(Some(Item::Via(*id)), alone, Item::Via(*id));
        }
        let pads = b.footprints.iter().filter(|_| q.through_pads);
        for (id, f) in pads {
            for pad in &f.footprint.pads {
                if net.is_none() || f.nets.get(&pad.number) != net.as_ref() {
                    continue;
                }
                let mut f = f.clone();
                f.footprint.pads = vec![pad.clone()];
                f.nets = [(pad.number.clone(), one.clone())].into();
                let alone = Board {
                    footprints: [(*id, f)].into(),
                    ..Default::default()
                };
                add(None, alone, Item::Footprint(*id));
            }
        }
        let (mut todo, mut rest): (Vec<Piece>, Vec<Piece>) =
            (rest.into_iter()).partition(|x| x.0.as_ref().is_some_and(|i| q.items.contains(i)));
        while let Some((item, me, r)) = todo.pop() {
            let near =
                |o: &(Pt, Pt)| r.0.x <= o.1.x && o.0.x <= r.1.x && r.0.y <= o.1.y && o.0.y <= r.1.y;
            let mut i = 0;
            while i < rest.len() {
                if !near(&rest[i].2) {
                    i += 1;
                    continue;
                }
                let o = &rest[i].1;
                // The other piece is put on the same board for a moment.
                let mut both = me.clone();
                both.tracks.extend(o.tracks.clone());
                both.vias.extend(o.vias.clone());
                // Two pads of one part share its id.
                let ids = (1u128..).map(FootprintId);
                let all = me.footprints.values().chain(o.footprints.values());
                both.footprints = ids.zip(all.cloned()).collect();
                if cc_net::ratsnest(&both).is_empty() {
                    todo.push(rest.swap_remove(i));
                } else {
                    i += 1;
                }
            }
            found.extend(item);
        }
    }
    for i in &found {
        if let Item::Track(id) = i
            && let Some(t) = b.tracks.get(id)
        {
            let path = flatten(&t.seg);
            let long = path.windows(2).map(|w| cc_geom::dist(w[0], w[1]));
            lengths += long.sum::<f64>().round() as i64;
        }
    }
    Ok(json!({"items": found, "length": lengths}))
}
