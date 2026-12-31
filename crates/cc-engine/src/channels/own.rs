//! What one channel has of its own: fields that differ from the drawing, and the way out to a sheet of its own.
use crate::edit_ops::shift::{self, around, snap};
use crate::run::{GRID, Res, bad, err, on_wire, params, sheet_of};
use cc_model::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

params! {
    AssignP { symbols: Vec<SymbolId>, fitted: Option<bool>, #[serde(default)] fields: BTreeMap<String, Option<String>> }
    SeparateP { channel: String }
}
fn is_fitted(y: &Symbol) -> bool {
    let yes = |v: &String| v.trim().eq_ignore_ascii_case("yes");
    !y.fields.get("dnp").is_some_and(yes)
}
/// Fields of parts in some channels. What is the same as on the drawing is not kept.
pub fn assign(next: &mut Arc<Project>, mut q: AssignP) -> Res<Value> {
    q.fields = crate::edit_ops::known_keys(q.fields);
    if q.symbols.is_empty() {
        return Err(bad("symbols", "Give at least one symbol"));
    }
    if q.fitted.is_none() && q.fields.is_empty() {
        return Err(bad("fields", "Give fitted or at least one field"));
    }
    if !next.has_channels() {
        let message = "No sheet is used more than once; set the fields with schematic.set_fields";
        return Err(bad("symbols", message));
    }
    crate::variants::may_differ("a channel", q.fields.keys())?;
    // The channels as they are drawn, without what differs already.
    let mut plain = (**next).clone();
    plain.channels.clear();
    let flat = plain.expanded().into_owned();
    let uses = next.uses();
    let mut sets: Vec<(SymbolId, BTreeMap<String, String>)> = Vec::new();
    for id in crate::run::whole(&flat, q.symbols.iter().copied()) {
        let sheet = sheet_of(&flat, id)?;
        let y = &flat.sheets[&sheet].symbols[&id];
        if uses.iter().any(|u| u.id == sheet && u.suffix.is_empty()) {
            let message = format!(
                "{} is on a sheet that is used once; set its fields with schematic.set_fields",
                y.designator
            );
            return Err(bad("symbols", message));
        }
        // "MPN" changes the field that the design calls "Part number".
        let part = next.parts.get(&y.part).map(|x| &x.fields);
        let mut own = next.channels.get(&id).cloned().unwrap_or_default();
        for (k, x) in &q.fields {
            own.retain(|n, _| !cc_fab::same_field(n, k));
            let Some(x) = x else { continue };
            for k in aliases(y, part, k) {
                if y.fields.get(&k).map_or("", |v| v) != x {
                    own.insert(k, x.clone());
                }
            }
        }
        match q.fitted {
            Some(on) if on != is_fitted(y) => {
                own.insert("dnp".into(), if on { "" } else { "yes" }.into());
            }
            Some(_) => {
                own.remove("dnp");
            }
            None => {}
        }
        sets.push((id, own));
    }
    let p = Arc::make_mut(next);
    for (id, own) in sets {
        if own.is_empty() {
            p.channels.remove(&id);
        } else {
            p.channels.insert(id, own);
        }
    }
    Ok(json!({}))
}
/// What the part calls this field: every such name on the symbol, so none of them says something else; else the one of
/// the library, else the name itself.
fn aliases(y: &Symbol, part: Option<&BTreeMap<String, String>>, key: &str) -> Vec<String> {
    let like = |f: &BTreeMap<String, String>| -> Vec<String> {
        let all = f.keys().filter(|n| cc_fab::same_field(n, key));
        all.cloned().collect()
    };
    let mut all = like(&y.fields);
    if all.is_empty() {
        all = part.map(like).unwrap_or_default();
        all.truncate(1);
    }
    if all.is_empty() {
        all.push(key.to_owned());
    }
    all
}
/// Channels that have something of their own on the part, such as "R2_CH3".
pub(crate) fn own_values(p: &Project, id: SymbolId) -> Vec<String> {
    let all = p
        .channels
        .values()
        .flat_map(|f| f.keys().map(String::as_str));
    hidden(p, &[id], &all.collect::<Vec<_>>())
}
/// Channels whose own fields hide an edit of the drawing, such as "R2_CH3".
pub(crate) fn hidden(p: &Project, ids: &[SymbolId], keys: &[&str]) -> Vec<String> {
    let mut out = BTreeSet::new();
    if p.channels.is_empty() {
        return Vec::new();
    }
    for u in p.uses() {
        let Some(s) = p.sheets.get(&u.drawing) else {
            continue;
        };
        for (k, y) in s.symbols.iter().filter(|x| ids.contains(x.0)) {
            let own = p.channels.get(&u.symbol(*k));
            let hides = |f: &BTreeMap<String, String>| {
                let same = |n: &String| keys.iter().any(|k| cc_fab::same_field(n, k));
                f.keys().any(same)
            };
            if own.is_some_and(hides) {
                out.insert(format!("{}{}", y.designator, u.suffix));
            }
        }
    }
    out.into_iter().collect()
}
/// After every command: what a channel has of its own goes with the channel, and into the drawing when no other
/// channel shows that.
pub(crate) fn tidy(next: &mut Arc<Project>) {
    if next.channels.is_empty() {
        return;
    }
    let mut keep = BTreeMap::new();
    let mut into: Vec<(SheetId, SymbolId, BTreeMap<String, String>)> = Vec::new();
    for u in next.uses() {
        let Some(s) = next.sheets.get(&u.drawing) else {
            continue;
        };
        for (k, y) in &s.symbols {
            let id = u.symbol(*k);
            let Some(own) = next.channels.get(&id) else {
                continue;
            };
            // The drawing may have got the field under another name since.
            let part = next.parts.get(&y.part).map(|x| &x.fields);
            let mut f: BTreeMap<String, String> = BTreeMap::new();
            for (k, x) in own {
                f.extend(aliases(y, part, k).into_iter().map(|k| (k, x.clone())));
            }
            if u.suffix.is_empty() {
                into.push((u.drawing, *k, f.clone()));
            } else {
                keep.insert(id, f.clone());
            }
        }
    }
    if keep == next.channels {
        return;
    }
    let p = Arc::make_mut(next);
    p.channels = keep;
    for (sheet, id, f) in into {
        if let Some(y) = (p.sheets.get_mut(&sheet)).and_then(|s| s.symbols.get_mut(&id)) {
            y.change(&f);
        }
    }
}

/// How many channels the box of a sheet stands for. A channel with a sheet of its own stays out of it; one whose sheet
/// was deleted since comes back.
pub(crate) fn set_count(p: &mut Project, sheet: SheetId, n: u16) -> Res<Value> {
    let missing = || crate::run::missing("child sheet");
    let apart = p.sheets.get(&sheet).ok_or_else(missing)?.apart.clone();
    let parents = p.sheets.iter();
    let mut places = parents.filter_map(|(k, s)| {
        let i = s.children.iter().position(|c| c.sheet == sheet)?;
        Some((*k, i))
    });
    let (up, place) = places.next().ok_or_else(missing)?;
    // The channels the box stands for, by number; a box without channels is the first one.
    let all = |p: &Project| -> Vec<(u16, SheetId)> {
        let uses = p.uses();
        let ups: BTreeSet<SheetId> = uses
            .iter()
            .filter(|u| u.drawing == up)
            .map(|u| u.id)
            .collect();
        let own = uses
            .iter()
            .filter(|u| u.parent.is_some_and(|x| x.1 == place && ups.contains(&x.0)));
        own.map(|u| (u.number.max(1), u.id)).collect()
    };
    let boxed = |p: &mut Project, n: u16, apart: Vec<u16>| {
        let mut all = p.sheets.values_mut().flat_map(|s| &mut s.children);
        let r = all.find(|c| c.sheet == sheet)?;
        r.repeat = if n == 1 { 0 } else { n };
        p.sheets.get_mut(&sheet)?.apart = apart;
        Some(())
    };
    let name = |k: u16| {
        let base = p.sheets.get(&sheet).map_or("", |s| s.name.trim());
        let digit = base.ends_with(|x: char| x.is_ascii_digit());
        format!("{base}{}{k}", if digit { "_" } else { "" })
    };
    let mut still = Vec::new();
    for k in apart {
        // Is what it became still there? Then a second one would have its names.
        let mut trial = p.clone();
        let rest = (1..=k.max(2)).filter(|n| *n != k).collect();
        boxed(&mut trial, k.max(2), rest).ok_or_else(missing)?;
        let flat = trial.expanded();
        let own: BTreeSet<SheetId> = all(&trial).into_iter().map(|u| u.1).collect();
        let mine: BTreeSet<&str> = (flat.sheets.iter())
            .filter(|s| own.contains(s.0))
            .flat_map(|s| s.1.symbols.values().map(|y| y.designator.as_str()))
            .filter(|d| !d.trim().is_empty() && !d.ends_with('?'))
            .collect();
        let others = flat.sheets.iter().filter(|s| !own.contains(s.0));
        let mut others = others.flat_map(|s| s.1.symbols.values());
        let sheet_there = p
            .sheets
            .values()
            .any(|s| s.name.trim().eq_ignore_ascii_case(&name(k)));
        if sheet_there || others.any(|y| mine.contains(y.designator.as_str())) {
            still.push(k);
        }
    }
    let now: BTreeSet<u16> = all(p).into_iter().map(|x| x.0).collect();
    if !now.iter().any(|k| *k <= n && !still.contains(k)) {
        let now: Vec<String> = now.into_iter().map(&name).collect();
        let message = format!(
            "The box stands for {}, and with {n} for none of them: their parts would be lost. Keep more channels, or delete the box",
            now.join(", ")
        );
        return Err(bad("channels", message));
    }
    let named: Vec<String> = still
        .iter()
        .filter(|k| **k <= n)
        .map(|k| name(*k))
        .collect();
    boxed(p, n, still).ok_or_else(missing)?;
    let mut out = json!({});
    if n > 1 && !named.is_empty() {
        out["on_their_own"] = json!(named);
    }
    Ok(out)
}
/// Writes one use out as a sheet with a drawing of its own.
struct Writer<'a> {
    old: &'a Project,
    uses: Vec<Use>,
    new: Project,
    /// Of every new drawing the use it was written for: that gives the ids of what is on it.
    made: BTreeMap<SheetId, Use>,
}
impl Writer<'_> {
    /// `to`: the new sheet. With the id of the drawing itself the things on it keep their ids.
    fn write(&mut self, u: &Use, to: SheetId) {
        let old = self.old;
        let Some(drawn) = old.sheets.get(&u.drawing) else {
            return;
        };
        let as_new = Use {
            id: to,
            ..u.clone()
        };
        let mut s = as_new.write_out(drawn);
        for k in drawn.symbols.keys() {
            if let (Some(f), Some(y)) = (
                old.channels.get(&u.symbol(*k)),
                s.symbols.get_mut(&as_new.symbol(*k)),
            ) {
                y.change(f);
            }
        }
        self.made.insert(to, as_new);
        for (i, c) in drawn.children.iter().enumerate() {
            let Some(child) = old.sheets.get(&c.sheet) else {
                continue;
            };
            let on = Some((u.id, i));
            let own = self.uses.iter().find(|x| x.parent == on).cloned();
            let id = if to == u.drawing {
                c.sheet
            } else {
                SheetId::new()
            };
            s.children.push(SheetRef {
                sheet: id,
                ..c.clone()
            });
            match own {
                // Used once in each channel: this one gets it all to itself.
                Some(own) if own.suffix == u.suffix => {
                    self.write(&own, id);
                }
                // One of several uses stays one, under a name that gives its parts the names they have.
                _ => {
                    let up = u.suffix.trim_start_matches('_');
                    let name = format!("{up}_{}", child.name.trim());
                    let same_as = Some(old.drawing(c.sheet)).filter(|d| *d != id);
                    let mut sheet = if same_as.is_none() {
                        child.clone()
                    } else {
                        Sheet {
                            apart: child.apart.clone(),
                            same_as,
                            ..Default::default()
                        }
                    };
                    sheet.name = name;
                    self.new.sheets.insert(id, sheet);
                }
            }
        }
        self.new.sheets.insert(to, s);
    }
}
/// Makes a channel, or another use of a sheet, a sheet of its own. Parts keep their names, so the board keeps its
/// footprints and routing.
pub fn separate(next: &mut Arc<Project>, q: SeparateP) -> Res<Value> {
    let old = next.clone();
    let uses = old.uses();
    let known: Vec<&Use> = uses.iter().filter(|u| !u.suffix.is_empty()).collect();
    let named = |u: &&&Use| u.name.eq_ignore_ascii_case(q.channel.trim());
    let Some(u) = known.iter().find(named).map(|u| (**u).clone()) else {
        return Err(super::unknown("channel", &q.channel, &known));
    };
    let stop = |m: String| Err(bad("channel", m));
    let up = u.parent.and_then(|x| uses.iter().find(|y| y.id == x.0));
    let (Some(up), Some((_, place))) = (up, u.parent) else {
        return stop(format!("{} is not in a box", u.name));
    };
    if !up.suffix.is_empty() {
        return stop(format!(
            "{} is inside {}, which is a channel too; give {} a sheet of its own first",
            u.name, up.name, up.name
        ));
    }
    let Some(c) = (old.sheets.get(&up.drawing)).and_then(|s| s.children.get(place)) else {
        return stop(format!("{} is not in a box", u.name));
    };
    let others: Vec<&Use> = (uses.iter())
        .filter(|x| x.drawing == u.drawing && x.id != u.id)
        .collect();
    if u.number > 0 && !others.iter().any(|x| x.parent == u.parent) {
        return stop(format!(
            "{} is the only channel left in its box; what is drawn for it changes nothing else",
            u.name
        ));
    }
    let boxes: usize = (old.sheets.values().flat_map(|s| &s.children))
        .filter(|c| old.drawing(c.sheet) == u.drawing)
        .map(|c| usize::from(c.repeat.max(1)))
        .sum();
    // Used once, a sheet does not say its name in the names of its parts.
    let inner = |x: &&&Use| {
        let up = x.parent.and_then(|p| uses.iter().find(|y| y.id == p.0));
        up.is_some_and(|y| !y.suffix.is_empty())
    };
    if let (0, 2, Some(x)) = (u.number, boxes, others.iter().find(inner)) {
        return stop(format!(
            "The parts of {} would lose the end of their names; give the channel it is in a sheet of its own first",
            x.name
        ));
    }
    // Before anything changes: the wires it hangs on.
    let stubs = if u.number > 0 {
        outside(&old, &u, up.drawing, c)?
    } else {
        Vec::new()
    };
    let matched = old.board.is_some() && crate::outputs::differences(&old).is_empty();
    let mut w = Writer {
        old: &old,
        uses: uses.clone(),
        new: (*old).clone(),
        made: BTreeMap::new(),
    };
    let mut to = u.id;
    if u.number > 0 {
        // The box gives its own id again when it gets the channel back.
        to = SheetId::new();
        w.write(&u, to);
        if let Some(s) = w.new.sheets.get_mut(&c.sheet) {
            s.apart.push(u.number);
            s.apart.sort_unstable();
        }
        attach(&mut w.new, up.drawing, c, to, stubs)?;
    } else if let (2, [other]) = (boxes, &others[..]) {
        // The other one is alone then and would lose the channel in its names, so it becomes a sheet of its own too.
        w.write(&u, u.id);
        w.write(other, other.id);
    } else if u.id == u.drawing {
        to = SheetId::new();
        w.write(&u, to);
        // The drawing moves to the next box that shows it.
        let heir = (old.sheets.iter()).find(|x| x.1.same_as == Some(u.drawing));
        let (Some((heir, there)), Some(drawn)) = (heir, w.new.sheets.remove(&u.drawing)) else {
            return stop(format!("Nothing else shows the sheet of {}", u.name));
        };
        for s in w.new.sheets.values_mut() {
            if s.same_as == Some(u.drawing) {
                s.same_as = Some(*heir);
            }
            for c in s.children.iter_mut().filter(|c| c.sheet == u.drawing) {
                c.sheet = to;
            }
        }
        let drawn = Sheet {
            name: there.name.clone(),
            apart: there.apart.clone(),
            same_as: None,
            ..drawn
        };
        w.new.sheets.insert(*heir, drawn);
    } else {
        w.write(&u, u.id);
    }
    let (mut new, made) = (w.new, w.made);
    new.check_channels().map_err(|m| bad("channel", m))?;
    // Who is who now: the same way through the boxes, from every use of the drawing.
    let now = new.uses();
    let mut ids: BTreeMap<SymbolId, SymbolId> = BTreeMap::new();
    for top in uses.iter().filter(|x| x.drawing == u.drawing) {
        let there = if top.id == u.id { to } else { top.id };
        let after = super::below(&now, there);
        for (way, a) in super::below(&uses, top.id) {
            // The new box holds one channel, not the first of several.
            let (Some(b), Some(s)) = (after.get(&way), old.sheets.get(&a.drawing)) else {
                continue;
            };
            for k in s.symbols.keys() {
                let own = made.get(&b.drawing).map_or(*k, |m| m.symbol(*k));
                ids.insert(a.symbol(*k), b.symbol(own));
            }
        }
    }
    let is = |id: &SymbolId| ids.get(id).copied().unwrap_or(*id);
    for f in new.board.iter_mut().flat_map(|b| b.footprints.values_mut()) {
        f.symbol = f.symbol.as_ref().map(is);
    }
    for v in new.variants.values_mut() {
        v.not_fitted = v.not_fitted.iter().map(is).collect();
        let fields = std::mem::take(&mut v.fields);
        v.fields = fields.into_iter().map(|(k, f)| (is(&k), f)).collect();
    }
    let own = std::mem::take(&mut new.channels);
    new.channels = own.into_iter().map(|(k, f)| (is(&k), f)).collect();
    // Written into the sheets that are drawn for one channel now.
    let mixed = new.uses();
    let single = |id: &SymbolId| {
        mixed.iter().any(|u| {
            let s = made
                .contains_key(&u.drawing)
                .then(|| new.sheets.get(&u.drawing));
            s.flatten().is_some_and(|s| s.symbols.contains_key(id))
        })
    };
    let done: Vec<SymbolId> = new.channels.keys().copied().filter(|k| single(k)).collect();
    for k in done {
        new.channels.remove(&k);
    }
    same_design(&old, &new, &is)?;
    *next = Arc::new(new);
    if matched {
        cc_net::update_board(Arc::make_mut(next));
    }
    Ok(json!({"sheet": to, "name": u.name}))
}
/// Every part has the name, the fields and the connections it had.
fn same_design(old: &Project, new: &Project, is: &dyn Fn(&SymbolId) -> SymbolId) -> Res<()> {
    let stop = |m: String| Err(err("blocked", m));
    let (a, b) = (old.expanded(), new.expanded());
    let there: BTreeMap<SymbolId, &Symbol> = b.symbols().collect();
    if there.len() != a.symbols().count() {
        return stop("A part would be lost or doubled".into());
    }
    for (k, y) in a.symbols() {
        let same = there.get(&is(&k));
        if same.is_none_or(|z| (&z.designator, &z.fields) != (&y.designator, &y.fields)) {
            let to = same.map_or("nothing", |z| &z.designator);
            return stop(format!(
                "{} would become {to}; rename the sheets so that no two channels have like names",
                y.designator
            ));
        }
    }
    let pins = |p: &Project, is: &dyn Fn(&SymbolId) -> SymbolId| -> BTreeSet<BTreeSet<PinRef>> {
        let nets = cc_net::extract(p).0.into_iter();
        let one = |r: PinRef| PinRef {
            symbol: is(&r.symbol),
            ..r
        };
        nets.map(|n| n.pins.into_iter().map(|x| one(x.1)).collect())
            .filter(|n: &BTreeSet<PinRef>| !n.is_empty())
            .collect()
    };
    let (was, now) = (pins(old, is), pins(new, &|k| *k));
    if let Some(net) = was.difference(&now).next() {
        let of = |r: &PinRef| {
            let name = there.get(&r.symbol).map_or("?", |y| &y.designator);
            format!("{name}.{}", r.pin)
        };
        let some: Vec<String> = net.iter().take(4).map(of).collect();
        return stop(format!(
            "The net with {} would change; name its wires at the sheet box first",
            some.join(", ")
        ));
    }
    Ok(())
}

/// A port of the new box, and the label of the wire it gets.
type Stub = (String, Pt, Option<(String, Option<WireId>)>);
/// What the ports of the box are joined to for this channel, by names of wires on the sheet with the box.
fn outside(old: &Project, u: &Use, on: SheetId, c: &SheetRef) -> Res<Vec<Stub>> {
    let sheet = &old.sheets[&on];
    let labels: BTreeSet<&str> = (sheet.wires.values())
        .filter_map(|w| Some(w.net_name.as_deref()?.trim()))
        .filter(|n| !n.is_empty())
        .collect();
    let bus = |n: &str| cc_net::bus_members(&old.harnesses, n);
    let powers = sheet.symbols.values().filter_map(|y| {
        let part = old.parts.get(&y.part)?;
        (part.pins.len() == 1 && part.prefix == "#PWR").then_some(part.name.as_str())
    });
    let mut names: BTreeSet<String> = powers.map(str::to_owned).collect();
    names.insert("0".into());
    for n in &labels {
        match bus(n) {
            Some(all) => names.extend(all),
            None => {
                names.insert((*n).to_owned());
            }
        }
    }
    let names: Vec<String> = names.into_iter().collect();
    // A trial wire for every name, far from everything, says which net that name is.
    let mut trial = old.clone();
    let mut probes: BTreeMap<WireId, usize> = BTreeMap::new();
    if let Some(s) = trial.sheets.get_mut(&on) {
        for (i, n) in names.iter().enumerate() {
            let at = Pt::new(i as i64 * GRID, -2 * crate::run::MAX_POINT);
            let id = WireId::new();
            probes.insert(id, i);
            let w = Wire {
                path: vec![at, at + Pt::new(0, GRID)],
                from: None,
                to: None,
                net_name: Some(n.clone()),
            };
            s.wires.insert(id, w);
        }
    }
    let nets = cc_net::extract(&trial).0;
    let drawn = &old.sheets[&u.drawing];
    let inside = |label: &str| {
        let w = (drawn.wires.iter())
            .find(|(_, w)| w.net_name.as_deref().map(str::trim) == Some(label))?;
        let id = u.wire(*w.0);
        nets.iter().find(|n| n.wires.contains(&(u.id, id)))
    };
    let below: BTreeSet<SheetId> = super::below(&old.uses(), u.id)
        .values()
        .map(|x| x.id)
        .collect();
    let mut out: Vec<Stub> = Vec::new();
    for (name, at) in &c.ports {
        let port = name.trim();
        let own = port
            .strip_prefix("Repeat(")
            .and_then(|n| n.strip_suffix(')'));
        let own = own.unwrap_or(port).trim();
        let direct = || {
            bad(
                "channel",
                format!("The port {name} is joined without a wire; draw a named wire at it first"),
            )
        };
        let label = if bus(own).is_some() {
            let wire = (sheet.wires.values())
                .filter(|w| on_wire(*at, &w.path))
                .find_map(|w| w.net_name.clone().filter(|n| bus(n).is_some()));
            let shared = |x: &SheetRef| x.sheet != c.sheet && x.ports.iter().any(|q| q.1 == *at);
            if wire.is_none() && sheet.children.iter().any(shared) {
                return Err(direct());
            }
            wire.map(|n| (n, None))
        } else {
            match inside(own) {
                None => None,
                Some(net) => {
                    let here = net.wires.iter().filter(|w| w.0 == on);
                    let named = here.clone().filter_map(|w| probes.get(&w.1)).min();
                    if let Some(i) = named {
                        Some((names[*i].clone(), None))
                    } else if let Some((_, w)) = here.min() {
                        // The wire has no name yet; the one its net has now fits.
                        let base = net.name.0.rsplit('/').next().unwrap_or("NET");
                        let mut taken = names.iter().map(|n| n.to_lowercase()).collect();
                        Some((cc_net::unique_name(base, &mut taken), Some(*w)))
                    } else if net.pins.iter().any(|x| !below.contains(&x.0))
                        || net.wires.iter().any(|x| !below.contains(&x.0))
                    {
                        return Err(direct());
                    } else {
                        None
                    }
                }
            }
        };
        out.push((own.to_owned(), *at - c.at, label));
    }
    Ok(out)
}
/// Puts a box for the new sheet below everything else, its ports on short wires with the names of the old ones.
fn attach(
    p: &mut Project,
    on: SheetId,
    like: &SheetRef,
    sheet: SheetId,
    stubs: Vec<Stub>,
) -> Res<()> {
    let s = &p.sheets[&on];
    let items = (s.symbols.keys().map(|k| Item::Symbol(on, *k)))
        .chain(s.wires.keys().map(|k| Item::Wire(on, *k)))
        .chain(s.shapes.keys().map(|k| Item::Shape(on, *k)))
        .chain(s.children.iter().map(|c| Item::Sheet(on, c.sheet)));
    let all = items.filter_map(|i| shift::bounds(p, &i)).reduce(around);
    let low = all.map_or(0, |b| b.1.y.0);
    let at = Pt {
        x: like.at.x,
        y: Nm(snap(low) + 6 * GRID),
    };
    if at.y.0 + like.size.y.0 > crate::run::MAX_POINT {
        return Err(err("blocked", "There is no room below the drawing"));
    }
    let Some(s) = p.sheets.get_mut(&on) else {
        return Ok(());
    };
    let mut ports = Vec::new();
    let mut names: BTreeMap<WireId, String> = BTreeMap::new();
    for (name, d, label) in stubs {
        let from = at + d;
        if let Some((label, wire)) = label {
            let out = match () {
                () if d.x == Nm(0) => Pt::new(-4 * GRID, 0),
                () if d.x == like.size.x => Pt::new(4 * GRID, 0),
                () if d.y == Nm(0) => Pt::new(0, -2 * GRID),
                () => Pt::new(0, 2 * GRID),
            };
            // Two ports on one wire without a name get the same name.
            let label = match wire {
                Some(w) => names.entry(w).or_insert(label).clone(),
                None => label,
            };
            let w = Wire {
                path: vec![from, from + out],
                from: None,
                to: None,
                net_name: Some(label),
            };
            s.wires.insert(WireId::new(), w);
        }
        ports.push((name, from));
    }
    for (w, name) in names {
        if let Some(w) = s.wires.get_mut(&w) {
            w.net_name = Some(name);
        }
    }
    s.children.push(SheetRef {
        sheet,
        at,
        size: like.size,
        ports,
        repeat: 0,
        channel: None,
    });
    Ok(())
}
