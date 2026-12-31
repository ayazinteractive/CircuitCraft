//! Channels: what an edit says about a part of one, and the layout of one copied to the others.
use crate::edit_ops::shift::around;
use crate::layout::{report, world};
use crate::run::{Res, bad, board, board_mut, params, parse};
use crate::table::schema;
use crate::{Access, CommandError, CommandSpec, Effect};
use cc_drc::{Copper, Drc};
use cc_geom::place;
use cc_model::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

params! {
    CopyP { from: String, to: Option<Vec<String>>, step: Option<Pt> }
}
pub const COMMANDS: &[CommandSpec] = &[CommandSpec {
    id: "board.copy_layout",
    label: "Copy layout to other channels",
    icon: "copy",
    shortcut: None,
    effect: Effect::Edit,
    input: concat!(
        r#"{"type":"object","description":"Places the parts of the other channels of a sheet like those of one channel and copies its tracks, vias and pours. Without step the part with the most pads stays where it is in each channel and the others go around it. Copper that breaks a clearance is left out and listed","properties":{"from":{"type":"string","description":"The finished channel, such as CH1; project.inspect lists them"},"to":{"type":"array","items":{"type":"string"},"minItems":1,"description":"Default: every other channel of that sheet"},"step":"#,
        schema!(pt),
        r#"},"required":["from"],"additionalProperties":false}"#
    ),
}];
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, _access: &Access) -> Option<Res<Value>> {
    (id == "board.copy_layout").then(|| parse(v).and_then(|q| copy_layout(next, q)))
}

/// Why a part that only a channel has cannot be edited there.
fn only_drawn(p: &Project, u: &Use, symbol: SymbolId, field: &str) -> CommandError {
    let sheet = p.sheets.get(&u.drawing);
    let own = sheet.and_then(|s| s.symbols.get(&symbol));
    let (sheet, own) = (
        sheet.map_or("", |s| &s.name),
        own.map_or("", |y| &y.designator),
    );
    bad(
        field,
        format!(
            "{own}{} is {own} in channel {}; edit {own} on sheet {sheet} (id {}), it changes in every channel. Use a variant for what differs",
            u.suffix,
            u.name,
            String::from(symbol)
        ),
    )
}
pub(crate) fn not_drawn(p: &Project, id: SymbolId) -> Option<CommandError> {
    let (u, symbol) = p.has_channels().then(|| p.drawn(id))??;
    Some(only_drawn(p, &u, symbol, "id"))
}
/// The same for a name such as U1_CH2.
pub(crate) fn named_channel(p: &Project, name: &str, field: &str) -> Option<CommandError> {
    let id = p.has_channels().then(|| {
        let flat = p.expanded();
        let found = flat.symbols().find(|x| x.1.designator == name);
        found.map(|x| x.0)
    })??;
    let (u, symbol) = p.drawn(id)?;
    Some(only_drawn(p, &u, symbol, field))
}
/// Analyses name their source by designator, which numbering and channels change: V1 becomes V1_CH1.
pub(crate) fn sources_follow(id: &str, old: &Project, next: &mut Arc<Project>) {
    // Another project has other symbols.
    if id.starts_with("project.") || next.analyses.is_empty() || next.sheets == old.sheets {
        return;
    }
    let (was, is) = (old.expanded(), next.expanded());
    let names: BTreeMap<SymbolId, &str> = is.symbols().map(|(k, y)| (k, &*y.designator)).collect();
    let mut analyses = next.analyses.clone();
    for a in analyses.values_mut() {
        let (Analysis::DcSweep { source, .. }
        | Analysis::Noise { source, .. }
        | Analysis::TransferFunction { source, .. }) = a
        else {
            continue;
        };
        let own = was
            .symbols()
            .filter(|x| x.1.designator.eq_ignore_ascii_case(source));
        let new: BTreeSet<&str> = own.filter_map(|x| names.get(&x.0).copied()).collect();
        // Of two parts with one name nobody knows which was meant.
        if let (1, Some(new)) = (new.len(), new.first())
            && !new.eq_ignore_ascii_case(source)
        {
            *source = (*new).to_owned();
        }
    }
    if analyses != next.analyses {
        Arc::make_mut(next).analyses = analyses;
    }
}
/// After a deletion: no channel may lose its drawing.
pub(crate) fn none_left_behind(p: &Project) -> Res<()> {
    let lost = |s: &&Sheet| s.same_as.is_some_and(|of| !p.sheets.contains_key(&of));
    let lost: Vec<&str> = (p.sheets.values().filter(lost))
        .map(|s| s.name.as_str())
        .collect();
    if lost.is_empty() {
        return Ok(());
    }
    Err(bad(
        "items",
        format!(
            "{} shows what is drawn on this sheet; delete that box first",
            lost.join(", ")
        ),
    ))
}

/// The use and everything below it, with the way there.
fn below(uses: &[Use], top: SheetId) -> BTreeMap<Vec<(usize, u16)>, &Use> {
    let mut way: BTreeMap<SheetId, Vec<(usize, u16)>> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for u in uses {
        let here = if u.id == top {
            Vec::new()
        } else {
            let Some((up, i)) = u.parent else { continue };
            let Some(up) = way.get(&up) else { continue };
            up.iter().copied().chain([(i, u.number)]).collect()
        };
        way.insert(u.id, here.clone());
        out.insert(here, u);
    }
    out
}
type Pair = (FootprintId, FootprintId);
/// Which part is which in two channels, and the designators of those the board does not have.
fn pairs(p: &Project, uses: &[Use], from: &Use, to: &Use) -> (Vec<Pair>, Vec<String>) {
    let placed: BTreeMap<SymbolId, FootprintId> = (p.board.iter())
        .flat_map(|b| &b.footprints)
        .filter_map(|(id, f)| Some((f.symbol?, *id)))
        .collect();
    let (a, b) = (below(uses, from.id), below(uses, to.id));
    let (mut out, mut missing) = (Vec::new(), Vec::new());
    for (way, x) in a {
        let (Some(y), Some(s)) = (b.get(&way), p.sheets.get(&x.drawing)) else {
            continue;
        };
        for (k, symbol) in &s.symbols {
            match (placed.get(&x.symbol(*k)), placed.get(&y.symbol(*k))) {
                (Some(i), Some(j)) => out.push((*i, *j)),
                (Some(_), None) => missing.push(format!("{}{}", symbol.designator, y.suffix)),
                _ => {}
            }
        }
    }
    (out, missing)
}
fn moved(s: &Seg, go: &dyn Fn(Pt) -> Pt) -> Seg {
    match *s {
        Seg::Line { a, b } => Seg::Line { a: go(a), b: go(b) },
        Seg::Arc { a, mid, b } => Seg::Arc {
            a: go(a),
            mid: go(mid),
            b: go(b),
        },
    }
}
fn copy_layout(next: &mut Arc<Project>, q: CopyP) -> Res<Value> {
    let old = next.clone();
    let uses = old.uses();
    let names = |all: &[&Use]| -> String {
        let all: Vec<&str> = all.iter().map(|u| u.name.as_str()).collect();
        all.join(", ")
    };
    let channels: Vec<&Use> = uses
        .iter()
        .filter(|u| {
            let same = uses.iter().filter(|x| x.drawing == u.drawing).count();
            same > 1
        })
        .collect();
    let find = |name: &str, all: &[&Use], field: &str| -> Res<Use> {
        let found = all
            .iter()
            .find(|u| u.name.eq_ignore_ascii_case(name.trim()));
        found.map(|u| (**u).clone()).ok_or_else(|| {
            let known = if all.is_empty() {
                "this project has none; set the channels of a sheet box first".into()
            } else {
                format!("use one of {}", names(all))
            };
            bad(field, format!("No channel is called {name}; {known}"))
        })
    };
    let from = find(&q.from, &channels, "from")?;
    let siblings: Vec<&Use> = channels
        .into_iter()
        .filter(|u| u.drawing == from.drawing && u.id != from.id)
        .collect();
    let to: Vec<Use> = match &q.to {
        Some(list) => (list.iter())
            .map(|n| find(n, &siblings, "to"))
            .collect::<Res<_>>()?,
        None => siblings.iter().map(|u| (**u).clone()).collect(),
    };
    board(&old)?;
    let mut parts: BTreeSet<FootprintId> = BTreeSet::new();
    let (mut done, mut absent, mut locked) = (Vec::new(), Vec::new(), Vec::new());
    let (mut tracks, mut vias, mut zones) = (Vec::new(), Vec::new(), Vec::new());
    for (n, to) in (1i64..).zip(&to) {
        let (pairs, mut missing) = pairs(&old, &uses, &from, to);
        absent.append(&mut missing);
        let b = board_mut(next)?;
        // Taken from the board as it was, so a channel that was moved a moment ago is no pattern.
        let source: Vec<(Placed, FootprintId)> = (pairs.iter())
            .filter_map(|(i, j)| Some((b.footprints.get(i)?.clone(), *j)))
            .collect();
        let anchor = source
            .iter()
            .max_by_key(|(f, _)| (f.footprint.pads.len(), std::cmp::Reverse(&f.designator)));
        let Some((a, z)) =
            anchor.and_then(|(f, j)| Some((f.clone(), b.footprints.get(j)?.clone())))
        else {
            return Err(bad(
                "from",
                format!(
                    "The board has no parts of {} and {}; run board.update_from_schematic first",
                    from.name, to.name
                ),
            ));
        };
        if q.step.is_none() && a.back != z.back {
            return Err(bad(
                "to",
                format!(
                    "{} is on the other side than {}; flip it first or give step",
                    z.designator, a.designator
                ),
            ));
        }
        let turn = Angle((z.rot.0 - a.rot.0).rem_euclid(360_000));
        let go = move |q_: Pt| match q.step {
            Some(by) => q_ + Pt::new(by.x.0 * n, by.y.0 * n),
            None => place(q_ - a.at, z.at, turn, false),
        };
        let turn = if q.step.is_some() { Angle(0) } else { turn };

        // The nets of the channel, and which of them stay inside it.
        let mut nets: BTreeMap<NetName, NetName> = BTreeMap::new();
        let mut unclear: BTreeSet<NetName> = BTreeSet::new();
        for (f, j) in &source {
            let there = b
                .footprints
                .get(j)
                .map(|f| f.nets.clone())
                .unwrap_or_default();
            for (pad, net) in &f.nets {
                let Some(new) = there.get(pad) else { continue };
                if nets
                    .insert(net.clone(), new.clone())
                    .is_some_and(|x| x != *new)
                {
                    unclear.insert(net.clone());
                }
            }
        }
        nets.retain(|n, _| !unclear.contains(n));
        let own: BTreeSet<FootprintId> = pairs.iter().map(|x| x.0).collect();
        let others = b.footprints.iter().filter(|(k, _)| !own.contains(k));
        let outside: BTreeSet<NetName> =
            others.flat_map(|(_, f)| f.nets.values().cloned()).collect();
        let Some(room) = source.iter().map(|(f, _)| world(f)).reduce(around) else {
            continue;
        };
        let margin = Pt::mm(1.0, 1.0);
        let room = (room.0 - margin, room.1 + margin);
        let within =
            |q: Pt| (room.0.x..=room.1.x).contains(&q.x) && (room.0.y..=room.1.y).contains(&q.y);
        let corners = [
            room.0,
            Pt {
                x: room.1.x,
                y: room.0.y,
            },
            room.1,
            Pt {
                x: room.0.x,
                y: room.1.y,
            },
        ]
        .map(&go);
        let there = corners
            .iter()
            .map(|q| (*q, *q))
            .reduce(around)
            .unwrap_or_default();
        // Where its parts were, and where they go.
        let mine = pairs.iter().filter_map(|x| b.footprints.get(&x.1));
        let mine = mine.map(world).reduce(around).unwrap_or_default();
        let rooms = [there, (mine.0 - margin, mine.1 + margin)];
        let arrives = |q: Pt| {
            rooms
                .iter()
                .any(|r| (r.0.x..=r.1.x).contains(&q.x) && (r.0.y..=r.1.y).contains(&q.y))
        };
        let belongs = |net: &Option<NetName>, pts: &[Pt]| -> Option<NetName> {
            let net = net.as_ref()?;
            let new = nets.get(net)?;
            (!outside.contains(net) || pts.iter().all(|q| within(*q))).then(|| new.clone())
        };
        let ends = |s: &Seg| {
            let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = *s;
            [a, b]
        };
        let new_tracks: Vec<Track> = (b.tracks.values())
            .filter_map(|t| {
                Some(Track {
                    net: Some(belongs(&t.net, &ends(&t.seg))?),
                    seg: moved(&t.seg, &go),
                    locked: false,
                    ..t.clone()
                })
            })
            .collect();
        let new_vias: Vec<Via> = (b.vias.values())
            .filter_map(|v| {
                Some(Via {
                    net: Some(belongs(&v.net, &[v.at])?),
                    at: go(v.at),
                    locked: false,
                    ..v.clone()
                })
            })
            .collect();
        let new_zones: Vec<Zone> = (b.zones.values())
            .filter(|z| z.outline.iter().all(|q| within(*q)))
            .filter_map(|z| {
                let net = match &z.net {
                    Some(n) => Some(nets.get(n)?.clone()),
                    None => None,
                };
                Some(Zone {
                    net,
                    outline: z.outline.iter().map(|q| go(*q)).collect(),
                    fill: BTreeMap::new(),
                    filled_at: None,
                    ..z.clone()
                })
            })
            .collect();
        // What the channel had on its own nets makes room; nets it shares with others are left alone.
        let stale = |net: &Option<NetName>, pts: &[Pt]| {
            let of = |x: (&NetName, &NetName)| Some(x.1) == net.as_ref() && x.0 != x.1;
            let was = nets.iter().find(|x| of(*x)).map(|x| x.0);
            was.is_some_and(|n| !outside.contains(n) || pts.iter().all(|q| arrives(*q)))
        };
        b.tracks
            .retain(|_, t| t.locked || !stale(&t.net, &ends(&t.seg)));
        b.vias.retain(|_, v| v.locked || !stale(&v.net, &[v.at]));
        b.zones.retain(|_, z| !stale(&z.net, &z.outline));

        let mut count = 0;
        for (f, j) in &source {
            let Some(mine) = b.footprints.get_mut(j) else {
                continue;
            };
            let (at, rot) = (go(f.at), Angle((f.rot.0 + turn.0).rem_euclid(360_000)));
            if mine.locked {
                if (mine.at, mine.rot, mine.back) != (at, rot, f.back) {
                    locked.push(mine.designator.clone());
                }
                continue;
            }
            (mine.at, mine.rot, mine.back) = (at, rot, f.back);
            parts.insert(*j);
            count += 1;
        }
        done.push(
            json!({"channel": to.name, "parts": count, "tracks": new_tracks.len(),
            "vias": new_vias.len(), "pours": new_zones.len()}),
        );
        for t in new_tracks {
            if !b
                .tracks
                .values()
                .any(|x| (&x.net, x.layer, &x.seg) == (&t.net, t.layer, &t.seg))
            {
                let id = TrackId::new();
                b.tracks.insert(id, t);
                tracks.push(id);
            }
        }
        for v in new_vias {
            if !b.vias.values().any(|x| (&x.net, x.at) == (&v.net, v.at)) {
                let id = ViaId::new();
                b.vias.insert(id, v);
                vias.push(id);
            }
        }
        for z in new_zones {
            let same =
                |x: &Zone| (&x.net, &x.layers, &x.outline) == (&z.net, &z.layers, &z.outline);
            if !b.zones.values().any(same) {
                let id = ZoneId::new();
                b.zones.insert(id, z);
                zones.push(id);
            }
        }
    }
    // Copper that would break a rule is not put there.
    let drc = Drc::new(next);
    let b = board_mut(next)?;
    let mut left_out: BTreeMap<NetName, usize> = BTreeMap::new();
    let mut tell = |net: &Option<NetName>| {
        if let Some(n) = net {
            *left_out.entry(n.clone()).or_default() += 1;
        }
    };
    for id in tracks {
        if let Some(t) = b.tracks.get(&id)
            && !drc.clearance(Copper::Track(t)).is_empty()
        {
            tell(&t.net);
            b.tracks.remove(&id);
        }
    }
    for id in vias {
        if let Some(v) = b.vias.get(&id)
            && !drc.clearance(Copper::Via(v)).is_empty()
        {
            tell(&v.net);
            b.vias.remove(&id);
        }
    }
    let mut out = report(&old, next, &parts, BTreeSet::new())?;
    if let Some(o) = out.as_object_mut() {
        o.remove("left_behind");
    }
    out["copied"] = json!(done);
    let left_out: Vec<Value> = (left_out.iter())
        .map(|(n, k)| json!({"net": n, "pieces": k}))
        .collect();
    out["left_out"] = json!(left_out);
    out["locked"] = json!(locked);
    out["not_on_board"] = json!(absent);
    Ok(out)
}

#[cfg(test)]
mod tests;
