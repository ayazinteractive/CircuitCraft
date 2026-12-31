//! `route.auto`: the router proposes, and the connections are counted here before and after, not by the router.
use super::*;
use crate::board_ops::{TeardropP, teardrops};
use cc_drc::TEARDROP;
use cc_route::{OpenPin, RouteRequest, RouteScope};
use std::collections::{BTreeMap, BTreeSet};

type Rats = Vec<(NetName, Pt, Pt)>;

pub(super) fn run(next: &mut Arc<Project>, q: Auto, rev: u64, cancel: &Cancel) -> Res<Value> {
    if q.area.as_ref().is_some_and(|a| a.len() < 3) {
        return Err(bad("area", "An area needs at least 3 corners"));
    }
    // A teardrop goes with its track: it is no connection. The nets get theirs again at the end.
    let mut drops: BTreeSet<NetName> = BTreeSet::new();
    let teardrop = |z: &Zone| z.priority >= TEARDROP;
    let old: Vec<(ZoneId, Zone)> = (board(next)?.zones.iter())
        .filter(|z| teardrop(z.1))
        .map(|(id, z)| (*id, z.clone()))
        .collect();
    if !old.is_empty() {
        drops.extend(old.iter().filter_map(|z| z.1.net.clone()));
        board_mut(next)?.zones.retain(|_, z| !teardrop(z));
    }
    // The router uses filled zones as connections; one that is not filled would be routed with tracks.
    fill_zones(next, rev)?;
    let before = cc_net::ratsnest(board(next)?).len();
    let request = RouteRequest {
        scope: (q.nets.clone()).map_or(RouteScope::All, RouteScope::Nets),
        seed: q.seed,
        via_cost: 10,
        max_passes: 20,
        area: q.area.clone().unwrap_or_default(),
        via_in_pad: q.via_in_pad,
        improve: q.improve,
        rip: q.rip,
    };
    let r = cc_route::autoroute(next, &request, &mut |_| {}, cancel);
    cancelled(cancel)?;
    let mut out = json!({"tracks": r.tracks.len(), "vias": r.vias.len(), "messages": r.messages});
    if q.improve || q.rip {
        out["removed"] = json!({"tracks": r.removed.0.len(), "vias": r.removed.1.len()});
    }
    if !drops.is_empty() {
        drops.extend(r.tracks.iter().filter_map(|t| t.net.clone()));
    }
    let b = board_mut(next)?;
    b.tracks.retain(|id, _| !r.removed.0.contains(id));
    b.vias.retain(|id, _| !r.removed.1.contains(id));
    b.tracks
        .extend(r.tracks.into_iter().map(|t| (TrackId::new(), t)));
    b.vias.extend(r.vias.into_iter().map(|t| (ViaId::new(), t)));
    fill_zones(next, rev)?;
    let rats = cc_net::ratsnest(board(next)?);
    not_worse(before, rats.len())?;
    let (open, failed) = report(board(next)?, &request, &rats, r.open, r.failed);
    out["unrouted"] = json!(rats.len());
    out["open"] = json!(open);
    out["failed"] = json!(failed);
    if !drops.is_empty() {
        // The ones that fit the tracks as they are now keep their ids.
        board_mut(next)?.zones.extend(old);
        let b = board(next)?;
        let pads: BTreeSet<&NetName> = b
            .footprints
            .values()
            .flat_map(|f| f.nets.values())
            .collect();
        // Those of nets that are gone go too.
        let gone = |z: &Zone| teardrop(z) && z.net.as_ref().is_none_or(|n| !pads.contains(n));
        let gone: Vec<ZoneId> = (b.zones.iter().filter(|z| gone(z.1)))
            .map(|z| *z.0)
            .collect();
        drops.retain(|n| pads.contains(n));
        board_mut(next)?.zones.retain(|id, _| !gone.contains(id));
        let q = TeardropP {
            enable: true,
            nets: Some(drops.into_iter().collect()),
        };
        out["teardrops"] = teardrops(next, q)?["count"].take();
        fill_zones(next, rev)?;
        not_worse(before, cc_net::ratsnest(board(next)?).len())?;
    }
    Ok(out)
}
fn not_worse(before: usize, after: usize) -> Res<()> {
    if after <= before {
        return Ok(());
    }
    Err(err(
        "routing_worse",
        format!(
            "The new routing would leave {after} connections open instead of {before}, so nothing was changed"
        ),
    ))
}
/// Open pins and nets of the request as the copper has them. The router only adds the reasons.
fn report(
    b: &Board,
    r: &RouteRequest,
    rats: &Rats,
    pins: Vec<OpenPin>,
    nets: Vec<(NetName, String)>,
) -> (Vec<OpenPin>, Vec<(NetName, String)>) {
    let mut pads: BTreeMap<&NetName, Vec<(Pt, String)>> = BTreeMap::new();
    for f in b.footprints.values() {
        for p in &f.footprint.pads {
            if let Some(n) = f.nets.get(&p.number) {
                let at = cc_geom::place(p.at, f.at, f.rot, f.back);
                let pin = format!("{}.{}", f.designator, p.number);
                pads.entry(n).or_default().push((at, pin));
            }
        }
    }
    let asked = |(n, a, z): &&(NetName, Pt, Pt)| {
        let inside = |p: &Pt| r.area.is_empty() || cc_geom::in_ring(*p, &r.area);
        let named = match &r.scope {
            RouteScope::All => true,
            RouteScope::Nets(want) => want.contains(n),
        };
        named && inside(a) && inside(z)
    };
    let mut left: BTreeMap<&NetName, Vec<Pt>> = BTreeMap::new();
    for (n, a, z) in rats.iter().filter(asked) {
        left.entry(n).or_default().extend([*a, *z]);
    }
    let mut open: Vec<OpenPin> = (pins.into_iter())
        .filter(|o| left.contains_key(&o.net))
        .collect();
    let mut failed: Vec<(NetName, String)> = (nets.into_iter())
        .filter(|f| left.contains_key(&f.0) || !pads.contains_key(&f.0))
        .collect();
    for (n, at) in left {
        let why = "the copper does not join it, and the router did not notice";
        if !open.iter().any(|o| o.net == *n) {
            let near = |p: &Pt| {
                let all = pads.get(n).into_iter().flatten();
                let pin = all.min_by_key(|q| cc_geom::dist(q.0, *p) as i64);
                pin.map(|q| q.1.clone())
            };
            let names: BTreeSet<String> = at.iter().filter_map(near).collect();
            open.extend(names.into_iter().map(|pin| OpenPin {
                net: n.clone(),
                pin,
                why: why.into(),
            }));
        }
        if !failed.iter().any(|f| f.0 == *n) {
            failed.push((n.clone(), why.into()));
        }
    }
    (open, failed)
}
#[cfg(test)]
mod tests {
    #[test]
    fn more_open_connections_are_an_error() {
        assert!(super::not_worse(3, 3).is_ok() && super::not_worse(3, 1).is_ok());
        let e = super::not_worse(0, 24).unwrap_err();
        assert!(e.message.contains("24 connections open instead of 0"));
    }
}
