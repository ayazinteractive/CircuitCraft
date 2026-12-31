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
pub(crate) mod own;

params! {
    CopyP { from: String, to: Option<Vec<String>>, step: Option<Pt> }
}
pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "channel.assign",
        label: "Change parts in channel",
        icon: "component",
        shortcut: None,
        effect: Effect::Edit,
        input: r#"{"type":"object","description":"Gives parts of one channel values, fields or a fitted state of their own; the drawing and the other channels stay as they are. Parts are named as schematic.parts lists them, such as R2_CH3","properties":{"symbols":{"type":"array","minItems":1,"items":{"type":"string"}},"fitted":{"type":"boolean","description":"A part that is not fitted is left out of the assembly; it stays in the simulation, as on the drawing"},"fields":{"type":"object","description":"Value, part number or any other field; an empty text removes the field in this channel, null goes back to the drawing","additionalProperties":{"type":["string","null"]}}},"required":["symbols"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "channel.separate",
        label: "Give channel a sheet of its own",
        icon: "sheet",
        shortcut: None,
        effect: Effect::Edit,
        input: r#"{"type":"object","description":"Copies the drawing for one channel, or for one more use of a sheet, so it can be changed alone. Designators, footprints and routing stay. A channel of a repeated box gets a box below the drawing, joined by net names","properties":{"channel":{"type":"string","description":"Such as CH2; project.inspect lists them"}},"required":["channel"],"additionalProperties":false}"#,
    },
    CommandSpec {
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
    },
];
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, _access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "board.copy_layout" => parse(v).and_then(|q| copy_layout(next, q)),
        "channel.assign" => parse(v).and_then(|q| own::assign(next, q)),
        "channel.separate" => parse(v).and_then(|q| own::separate(next, q)),
        _ => return None,
    })
}

fn names(all: &[&Use]) -> String {
    let all: Vec<&str> = all.iter().map(|u| u.name.as_str()).collect();
    all.join(", ")
}
fn unknown(field: &str, name: &str, all: &[&Use]) -> CommandError {
    let known = if all.is_empty() {
        "this project has none; set the channels of a sheet box first".into()
    } else {
        format!("use one of {}", names(all))
    };
    bad(field, format!("No channel is called {name}; {known}"))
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
            "{own}{} is {own} in channel {}; edit {own} on sheet {sheet} (id {}), it changes in every channel, or set fields of this one with channel.assign",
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
/// The uses that show a drawing, and its things in them. After `channel.separate` none of them may carry the ids of the
/// drawing, so a drawn id is never looked up in the nets as it is.
pub(crate) fn shown(p: &Project, drawing: SheetId) -> Res<Vec<Use>> {
    let mut all = p.uses();
    all.retain(|u| u.drawing == drawing);
    if all.is_empty() {
        return Err(bad("sheet", "No box shows this sheet, so it has no nets"));
    }
    Ok(all)
}
type Member = (SheetId, Result<PinRef, WireId>);
fn members(n: &cc_net::Net) -> impl Iterator<Item = Member> + '_ {
    let pins = n.pins.iter().map(|(s, r)| (*s, Ok(r.clone())));
    pins.chain(n.wires.iter().map(|(s, w)| (*s, Err(*w))))
}
/// Says in the reply which nets a command joined or cut, whatever the command itself found out. New parts and wires do
/// not count, nor what is gone.
pub(crate) fn say_nets(id: &str, old: &Project, next: &Project, out: &mut Value) {
    // `channel.separate` gives the parts new ids and checks the nets itself.
    let quiet = [
        "channel.separate",
        "schematic.set_field",
        "schematic.set_fields",
    ];
    if id.starts_with("project.")
        || quiet.contains(&id)
        || old.root != next.root
        || (old.sheets == next.sheets && old.harnesses == next.harnesses)
    {
        return;
    }
    let (was, is) = (cc_net::extract(old).0, cc_net::extract(next).0);
    let place = |nets: &[cc_net::Net]| -> BTreeMap<Member, usize> {
        let all = nets.iter().enumerate();
        all.flat_map(|(i, n)| members(n).map(move |m| (m, i)))
            .collect()
    };
    let (before, after) = (place(&was), place(&is));
    // For these a loose pin on a net is what was asked for.
    let drawn = [
        "schematic.wire",
        "schematic.net",
        "schematic.connect",
        "schematic.place",
    ];
    let auto = |n: &NetName| {
        let digits = n.0.rsplit('/').next().and_then(|n| n.strip_prefix('N'));
        digits.is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
    };
    let loose = |n: &cc_net::Net| drawn.contains(&id) && n.pins.len() < 2 && auto(&n.name);
    let mut joined: Vec<&NetName> = Vec::new();
    for n in &is {
        let from: BTreeSet<usize> = members(n).filter_map(|m| before.get(&m).copied()).collect();
        let from: Vec<&cc_net::Net> = from
            .iter()
            .map(|i| &was[*i])
            .filter(|n| !loose(n))
            .collect();
        if from.len() > 1 {
            joined.extend(from.iter().map(|n| &n.name));
        }
    }
    let flat = next.expanded();
    let names: BTreeMap<SymbolId, &str> = flat
        .symbols()
        .map(|(k, y)| (k, y.designator.as_str()))
        .collect();
    let mut cut: Vec<(String, String)> = Vec::new();
    for n in &was {
        let mut parts: BTreeMap<usize, Vec<Member>> = BTreeMap::new();
        for m in members(n) {
            if let Some(i) = after.get(&m) {
                parts.entry(*i).or_default().push(m);
            }
        }
        // The largest piece is still the net; the others left it.
        let most = parts
            .iter()
            .max_by_key(|x| (x.1.len(), std::cmp::Reverse(*x.0)));
        let Some(most) = most.map(|x| *x.0).filter(|_| parts.len() > 1) else {
            continue;
        };
        let gone = parts.iter().filter(|x| *x.0 != most).flat_map(|x| x.1);
        let mut pins: Vec<String> = gone
            .filter_map(|m| m.1.as_ref().ok())
            .map(|r| format!("{}.{}", names.get(&r.symbol).unwrap_or(&"?"), r.pin))
            .collect();
        let more = pins.len().saturating_sub(4);
        pins.truncate(4);
        let mut text = pins.join(", ");
        if more > 0 {
            text += &format!(" and {more} more");
        }
        if text.is_empty() {
            text = "a wire".into();
        }
        cut.push((n.name.0.clone(), format!("{text} from net {}", n.name.0)));
    }
    let Some(o) = out.as_object_mut() else { return };
    // The command may have said some of it already, in its own words.
    let mut add = |key: &str, new: Vec<(String, String)>, said: &dyn Fn(&str, &str) -> bool| {
        let mut all = match o.get(key) {
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        for (net, text) in new {
            if !all
                .iter()
                .any(|x| x.as_str().is_some_and(|x| said(x, &net)))
            {
                all.push(json!(text));
            }
        }
        if !all.is_empty() {
            o.insert(key.into(), json!(all));
        }
    };
    let joined = joined.iter().map(|n| (n.0.clone(), n.0.clone())).collect();
    add("joined", joined, &|x, net| x == net);
    add("disconnected", cut, &|x, net| {
        x.ends_with(&format!(" from net {net}"))
    });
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
pub(crate) fn below(uses: &[Use], top: SheetId) -> BTreeMap<Vec<(usize, u16)>, &Use> {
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
        found
            .map(|u| (**u).clone())
            .ok_or_else(|| unknown(field, name, all))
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
mod mixed;
#[cfg(test)]
mod tests;
