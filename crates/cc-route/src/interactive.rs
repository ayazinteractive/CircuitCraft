//! Routing helpers behind the hand tools. Each returns a change; nothing edits the project.
mod pair;
mod push;
#[cfg(test)]
mod tests;
mod tune;
mod walk;
use cc_drc::{Copper, Drc, TEARDROP};
use cc_geom::{cross, dist};
use cc_model::*;
use std::collections::BTreeSet;

/// A change to the copper. It is only returned when it passes the design rules.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edit {
    pub remove: Vec<TrackId>,
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    pub move_vias: Vec<(ViaId, Pt)>,
}
/// Lays a track along `path` and shoves unlocked tracks and vias of other nets out of the way.
/// Zone fills do not block it: they are poured again after the change.
pub fn push(
    p: &Project,
    net: Option<&NetName>,
    layer: LayerId,
    path: &[Pt],
    width: Nm,
) -> Result<Edit, String> {
    push::push(p, net, layer, path, width)
}
/// Routes nets `a` and `b` side by side along the centre line `path`.
pub fn pair(
    p: &Project,
    a: &NetName,
    b: &NetName,
    layer: LayerId,
    path: &[Pt],
) -> Result<Edit, String> {
    pair::pair(p, a, b, layer, path)
}
/// Adds meanders to the net's unlocked tracks until it is `target` long.
pub fn tune(p: &Project, net: &NetName, target: Nm) -> Result<Edit, String> {
    tune::tune(p, net, target, &Cancel::default())
}
pub(crate) fn tune_until(
    p: &Project,
    net: &NetName,
    target: Nm,
    c: &Cancel,
) -> Result<Edit, String> {
    tune::tune(p, net, target, c)
}
/// Total track length of the net.
pub fn net_length(b: &Board, net: &NetName) -> Nm {
    let own = b.tracks.values().filter(|t| t.net.as_ref() == Some(net));
    Nm(own.map(|t| length(&t.seg)).sum::<f64>().round() as i64)
}
pub(crate) fn length(s: &Seg) -> f64 {
    let (a, m, b) = match s {
        Seg::Line { a, b } => return dist(*a, *b),
        Seg::Arc { a, mid, b } => (*a, *mid, *b),
    };
    if a == b {
        return std::f64::consts::PI * dist(a, m);
    }
    // The angle at `mid` is half of the arc that is not drawn.
    let rel = |p: Pt| ((p.x.0 - m.x.0) as f64, (p.y.0 - m.y.0) as f64);
    let ((ax, ay), (bx, by)) = (rel(a), rel(b));
    let at_mid = (cross(m, a, b).abs() as f64).atan2(ax * bx + ay * by);
    let rest = std::f64::consts::PI - at_mid;
    dist(a, b) * if rest < 1e-9 { 1.0 } else { rest / rest.sin() }
}

/// What the design rules and the connectivity need; fills and artwork are left out for speed.
pub(crate) fn strip(p: &Project) -> Result<Project, String> {
    let b = p.board.as_ref().ok_or("The project has no board")?;
    let bare = |f: &Placed| Placed {
        symbol: f.symbol,
        designator: f.designator.clone(),
        footprint: Footprint {
            pads: f.footprint.pads.clone(),
            drawings: (f.footprint.drawings.iter())
                .filter(|d| d.layer <= B_CU)
                .cloned()
                .collect(),
            ..Default::default()
        },
        nets: f.nets.clone(),
        value: String::new(),
        ..*f
    };
    let outline = |z: &Zone| Zone {
        net: z.net.clone(),
        layers: z.layers.clone(),
        outline: z.outline.clone(),
        fill: Default::default(),
        filled_at: None,
        ..*z
    };
    let edges = (b.drawings.iter()).filter(|d| d.1.layer == EDGE || d.1.layer <= B_CU);
    Ok(Project {
        board: Some(Board {
            layers: b.layers.clone(),
            outline: b.outline.clone(),
            footprints: b.footprints.iter().map(|(k, f)| (*k, bare(f))).collect(),
            tracks: b.tracks.clone(),
            vias: b.vias.clone(),
            // Teardrops are made again with the pour, so they never hold a track in place.
            zones: (b.zones.iter())
                .filter(|(_, z)| z.priority < TEARDROP)
                .map(|(k, z)| (*k, outline(z)))
                .collect(),
            drawings: edges.map(|(k, d)| (*k, d.clone())).collect(),
            dimensions: Vec::new(),
            finish: Default::default(),
        }),
        classes: p.classes.clone(),
        rules: p.rules.clone(),
        ..Default::default()
    })
}
/// Only copper rules block a route; pair and length rules are judged on the finished board.
fn hits(drc: &Drc, c: Copper) -> Vec<Finding> {
    let mut out = drc.clearance(c);
    out.retain(|f| ["short", "clearance", "keepout", "edge-clearance"].contains(&f.code.as_str()));
    out
}
fn lines(like: &Track, pts: &[Pt]) -> Vec<Track> {
    let line = |w: &[Pt]| Track {
        seg: Seg::Line { a: w[0], b: w[1] },
        ..like.clone()
    };
    pts.windows(2).map(line).collect()
}
/// Hole spacing is not part of `Drc::clearance`, so the vias are checked on a board of their own.
fn hole_hit(b: &Board, moved: &BTreeSet<ViaId>) -> Option<Finding> {
    let drilled = |f: &&Placed| f.footprint.pads.iter().any(|p| p.drill.is_some());
    let board = Board {
        vias: b.vias.clone(),
        footprints: (b.footprints.iter())
            .filter(|f| drilled(&f.1))
            .map(|(k, f)| (*k, f.clone()))
            .collect(),
        ..Default::default()
    };
    let found = Drc::new(&Project {
        board: Some(board),
        ..Default::default()
    })
    .check(&Cancel::default());
    found.into_iter().find(|f| {
        let ours = |i: &Item| matches!(i, Item::Via(v) if moved.contains(v));
        f.code == "hole-to-hole" && f.subjects.iter().any(ours)
    })
}
/// The one gate for every result: no new rule violation and no lost connection. `p` is stripped.
fn accept(p: &Project, e: Edit) -> Result<Edit, String> {
    let mut after = p.clone();
    let (Some(old), Some(new)) = (&p.board, &mut after.board) else {
        return Err("The project has no board".into());
    };
    let mut nets = BTreeSet::new();
    let mut known = Vec::new();
    let before = Drc::new(p);
    for id in &e.remove {
        if let Some(t) = new.tracks.remove(id) {
            known.extend(hits(&before, Copper::Track(&t)));
            nets.extend(t.net);
        }
    }
    for (id, at) in &e.move_vias {
        if let Some(v) = new.vias.get_mut(id) {
            v.at = *at;
            nets.extend(v.net.clone());
        }
    }
    (new.tracks).extend(e.tracks.iter().map(|t| (TrackId::new(), t.clone())));
    let moved: BTreeSet<ViaId> = e.move_vias.iter().map(|m| m.0).collect();
    let bad = (!moved.is_empty()).then(|| hole_hit(new, &moved)).flatten();
    let islands = |b: &Board| {
        let ours = |n: &Option<NetName>| n.as_ref().is_some_and(|n| nets.contains(n));
        let mut b = b.clone();
        b.tracks.retain(|_, t| ours(&t.net));
        b.vias.retain(|_, v| ours(&v.net));
        b.footprints
            .values_mut()
            .for_each(|f| f.nets.retain(|_, n| nets.contains(n)));
        cc_net::ratsnest(&b).len()
    };
    if !nets.is_empty() && islands(new) > islands(old) {
        return Err("The change would break a connection".into());
    }
    let drc = Drc::new(&after);
    let vias = after.board.iter().flat_map(|b| &b.vias);
    let vias = vias.filter(|v| moved.contains(v.0)).map(|v| v.1);
    let bad = bad.or_else(|| {
        (e.tracks.iter().map(Copper::Track))
            .chain(vias.map(Copper::Via))
            .flat_map(|c| hits(&drc, c))
            .find(|f| {
                let same = |k: &Finding| (&k.code, &k.subjects) == (&f.code, &f.subjects);
                !known.iter().any(same)
            })
    });
    match bad {
        Some(f) => Err(f.message),
        None => Ok(e),
    }
}
