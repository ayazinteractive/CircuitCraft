//! Hand routing: applies the edits `cc_route::interactive` returns.
use crate::run::{Res, TrackP, bad, board, board_mut, copper, err, params, path_ok};
use cc_model::*;
use cc_route::interactive::{self, Edit};
use serde_json::{Value, json};
use std::sync::Arc;

params! {
    PairP { a: NetName, b: NetName, layer: LayerId, path: Vec<Pt> }
    TuneP { net: NetName, length: Nm }
}
/// The width asked for, or the one the rules prefer.
pub fn width(p: &Project, q: &TrackP) -> Res<Nm> {
    let at = q.path.first().copied().unwrap_or_default();
    let width = q.width.unwrap_or_else(|| {
        cc_drc::Drc::new(p)
            .limits_for(q.net.as_ref(), q.layer, at)
            .width
            .map_or(Nm(250_000), |w| w.1)
    });
    if width.0 <= 0 {
        return Err(bad("width", "Width must be greater than zero"));
    }
    Ok(width)
}
fn known(p: &Project, net: &NetName, field: &str) -> Res<()> {
    let mut pads = board(p)?.footprints.values().flat_map(|f| f.nets.values());
    if !pads.any(|n| n == net) {
        return Err(bad(
            field,
            format!(
                "No pad on the board belongs to net {}; see net.list, or run board.update_from_schematic",
                net.0
            ),
        ));
    }
    Ok(())
}
fn apply(next: &mut Arc<Project>, e: Result<Edit, String>) -> Res<(Value, usize)> {
    let e = e.map_err(|m| err("no_route", m))?;
    let b = board_mut(next)?;
    let stale = || {
        err(
            "failed",
            "The router changed an item that is not on the board",
        )
    };
    let moved = e.remove.len() + e.move_vias.len();
    for id in &e.remove {
        b.tracks.remove(id).ok_or_else(stale)?;
    }
    for (id, at) in e.move_vias {
        b.vias.get_mut(&id).ok_or_else(stale)?.at = at;
    }
    let mut ids = Vec::new();
    for t in e.tracks {
        let id = TrackId::new();
        ids.push(String::from(id));
        b.tracks.insert(id, t);
    }
    for v in e.vias {
        let id = ViaId::new();
        ids.push(String::from(id));
        b.vias.insert(id, v);
    }
    Ok((json!(ids), moved))
}
pub fn push(next: &mut Arc<Project>, mut q: TrackP) -> Res<Value> {
    path_ok(&mut q.path)?;
    copper(next, q.layer)?;
    if let Some(n) = &q.net {
        known(next, n, "net")?;
    }
    let width = width(next, &q)?;
    let e = interactive::push(next, q.net.as_ref(), q.layer, &q.path, width);
    let (ids, moved) = apply(next, e)?;
    Ok(json!({"ids": ids, "moved": moved}))
}
pub fn pair(next: &mut Arc<Project>, mut q: PairP) -> Res<Value> {
    path_ok(&mut q.path)?;
    copper(next, q.layer)?;
    known(next, &q.a, "a")?;
    known(next, &q.b, "b")?;
    if q.a == q.b {
        return Err(bad("b", "A pair needs two different nets"));
    }
    let e = interactive::pair(next, &q.a, &q.b, q.layer, &q.path);
    Ok(json!({"ids": apply(next, e)?.0}))
}
pub fn tune(next: &mut Arc<Project>, q: TuneP) -> Res<Value> {
    known(next, &q.net, "net")?;
    if q.length.0 <= 0 {
        return Err(bad("length", "Length must be greater than zero"));
    }
    let e = interactive::tune(next, &q.net, q.length);
    apply(next, e)?;
    Ok(json!({"length": interactive::net_length(board(next)?, &q.net)}))
}
