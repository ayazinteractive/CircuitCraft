//! Command dispatch and shared helpers. `next` changes only through `Arc::make_mut`; on error the caller discards it.
mod auto;
use crate::edit_ops::shift;
use crate::{Access, CommandError, board_ops, library, outputs, rules, sheets, tracks};
use cc_model::*;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) type Res<T> = Result<T, CommandError>;
pub(crate) const GRID: i64 = 1_270_000;
const UNTITLED: &str = "Untitled";
/// 1 km; keeps geometry math from overflowing. Points are held to 1 m.
const MAX_COORD: f64 = 1e12;
pub(crate) const MAX_POINT: i64 = 1_000_000_000;

pub fn err(code: &str, message: impl Into<String>) -> CommandError {
    CommandError {
        code: code.into(),
        message: message.into(),
        field: None,
    }
}
pub(crate) fn bad(field: &str, message: impl Into<String>) -> CommandError {
    CommandError {
        field: Some(field.into()),
        ..err("invalid_params", message)
    }
}
pub(crate) fn failed(e: impl std::fmt::Display) -> CommandError {
    err("failed", e.to_string())
}
pub(crate) fn missing(what: &str) -> CommandError {
    err(
        "not_found",
        format!("Not found: {what}. Look it up with project.inspect or library.search"),
    )
}
fn may_write(path: &Path, overwrite: bool) -> Res<()> {
    if path.exists() && !overwrite {
        return Err(CommandError {
            field: Some("overwrite".into()),
            ..err(
                "exists",
                format!(
                    "{} already exists; pass overwrite: true to replace it",
                    path.display()
                ),
            )
        });
    }
    Ok(())
}
pub(crate) fn cancelled(c: &Cancel) -> Res<()> {
    if c.is_cancelled() {
        return Err(err("cancelled", "Cancelled"));
    }
    Ok(())
}
fn in_range(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_f64().is_some_and(|f| f.abs() <= MAX_COORD),
        Value::Array(a) => a.iter().all(in_range),
        Value::Object(o) => o.iter().all(|(k, v)| k == "seed" || in_range(v)),
        _ => true,
    }
}
pub fn parse<T: DeserializeOwned>(v: &Value) -> Res<T> {
    let v = if v.is_null() { json!({}) } else { v.clone() };
    if !v.is_object() {
        return Err(err("invalid_params", "Parameters must be a JSON object"));
    }
    if !in_range(&v) {
        return Err(err(
            "invalid_params",
            "A number is out of range; the limit is 1e12 in either direction",
        ));
    }
    if !io::points_within(&v, MAX_POINT) {
        return Err(err(
            "invalid_params",
            "A coordinate is out of range; the limit is 1 m (1000000000 nm) in either direction",
        ));
    }
    serde_json::from_value(v).map_err(|e| {
        let message = e.to_string();
        CommandError {
            code: "invalid_params".into(),
            field: message.split('`').nth(1).map(str::to_owned),
            message,
        }
    })
}
macro_rules! params { ($($n:ident { $($(#[$m:meta])* $f:ident: $t:ty),* })*) => { $(
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct $n { $($(#[$m])* pub $f: $t),* }
)* } }
pub(crate) use params;
params! {
    Empty {}
    PathP { path: PathBuf }
    WriteP { path: PathBuf, #[serde(default)] overwrite: bool }
    Delete { items: Vec<Item> }
    Place { part: String, at: Pt, rot: Option<Angle>, designator: Option<String>, value: Option<String>, sheet: Option<SheetId>, #[serde(default)] unit: u8 }
    SetUnit { id: SymbolId, unit: u8 }
    MoveSymbol { id: SymbolId, to: Pt }
    SymbolP { id: SymbolId }
    WireP { path: Vec<Pt>, net_name: Option<String>, sheet: Option<SheetId> }
    Connect { from: String, to: String }
    SetField { id: SymbolId, key: String, value: String }
    At { at: Pt, sheet: Option<SheetId> }
    Outline { width: Nm, height: Nm }
    MoveFootprint { id: FootprintId, to: Pt }
    FootprintP { id: FootprintId }
    TrackP { layer: LayerId, net: Option<NetName>, path: Vec<Pt>, width: Option<Nm> }
    ViaP { at: Pt, net: Option<NetName>, finish: Option<crate::finish::FinishP> }
    Auto { nets: Option<Vec<NetName>>, area: Option<Vec<Pt>>, #[serde(default)] seed: u64, #[serde(default)] via_in_pad: bool, #[serde(default)] improve: bool, #[serde(default)] rip: bool }
    Pour { net: NetName, layer: LayerId }
}

fn ensure_root(p: &mut Project) {
    if !p.sheets.contains_key(&p.root) {
        p.root = SheetId::new();
        p.sheets.insert(
            p.root,
            Sheet {
                name: "Main".into(),
                ..Default::default()
            },
        );
    }
}
pub(crate) fn ensure_board(p: &mut Project) -> &mut Board {
    p.board.get_or_insert_with(|| {
        let l = |id, name: &str, kind, thickness| Layer {
            id,
            name: name.into(),
            kind,
            thickness: Nm(thickness),
            epsilon_r: (kind == LayerKind::Dielectric).then_some(4.5),
        };
        Board {
            layers: vec![
                l(F_SILK, "F.SilkS", LayerKind::Silk, 0),
                l(F_MASK, "F.Mask", LayerKind::Mask, 10_000),
                l(F_CU, "F.Cu", LayerKind::Copper, 35_000),
                l(LayerId(100), "Core", LayerKind::Dielectric, 1_510_000),
                l(B_CU, "B.Cu", LayerKind::Copper, 35_000),
                l(B_MASK, "B.Mask", LayerKind::Mask, 10_000),
                l(B_SILK, "B.SilkS", LayerKind::Silk, 0),
                l(EDGE, "Edge.Cuts", LayerKind::Edge, 0),
            ],
            ..Default::default()
        }
    })
}
pub(crate) fn board(p: &Project) -> Res<&Board> {
    p.board.as_ref().ok_or_else(|| {
        err(
            "no_board",
            "The project has no board; run board.update_from_schematic or board.outline first",
        )
    })
}
pub(crate) fn board_mut(p: &mut Arc<Project>) -> Res<&mut Board> {
    board(p)?;
    Ok(ensure_board(Arc::make_mut(p)))
}
fn footprint(p: &mut Arc<Project>, id: FootprintId) -> Res<&mut Placed> {
    let f = board_mut(p)?
        .footprints
        .get_mut(&id)
        .ok_or_else(|| missing("footprint"))?;
    if f.locked {
        return Err(err(
            "locked",
            "The footprint is locked and cannot be changed",
        ));
    }
    Ok(f)
}
pub(crate) fn copper(p: &Project, layer: LayerId) -> Res<()> {
    let ok = board(p)?
        .layers
        .iter()
        .any(|l| l.id == layer && l.kind == LayerKind::Copper);
    ok.then_some(()).ok_or_else(|| {
        bad(
            "layer",
            "Not a copper layer; use the id of a copper layer on this board",
        )
    })
}
pub(crate) fn sheet_of(p: &Project, id: SymbolId) -> Res<SheetId> {
    p.sheets
        .iter()
        .find(|(_, s)| s.symbols.contains_key(&id))
        .map(|(k, _)| *k)
        .ok_or_else(|| crate::channels::not_drawn(p, id).unwrap_or_else(|| missing("symbol")))
}
pub(crate) fn sheet_mut(p: &mut Project, id: Option<SheetId>) -> Res<(SheetId, &mut Sheet)> {
    ensure_root(p);
    let id = id.unwrap_or(p.root);
    if let Some(s) = p.sheets.get(&id)
        && let Some(of) = s.same_as.and_then(|x| Some((x, p.sheets.get(&x)?)))
    {
        return Err(bad(
            "sheet",
            format!(
                "{} is another use of the sheet {}; edit that one (id {}), it changes in every channel",
                s.name,
                of.1.name,
                String::from(of.0)
            ),
        ));
    }
    let s = p.sheets.get_mut(&id).ok_or_else(|| missing("sheet"))?;
    Ok((id, s))
}
/// Every pin on the sheet with its world position.
pub(crate) fn pins(p: &Project, sheet: SheetId) -> Vec<(PinRef, Pt)> {
    let Some(s) = p.sheets.get(&sheet) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, sym) in &s.symbols {
        for pin in p.shown_part(sym).iter().flat_map(|x| &x.pins) {
            let r = PinRef {
                symbol: *id,
                pin: pin.number.clone(),
            };
            out.push((r, cc_geom::place(pin.at, sym.at, sym.rot, sym.mirror)));
        }
    }
    out
}
pub(crate) fn on_wire(p: Pt, path: &[Pt]) -> bool {
    path.contains(&p)
        || path
            .windows(2)
            .any(|w| cc_geom::strictly_inside(p, w[0], w[1]))
}
/// Orthogonal wire from a to b (L first, then Z). The best candidate touches no foreign pin or wire and, when it
/// replaces `old`, loses nothing that touched the old path; the last resort extends the old path. Of equally good ones
/// that is the one drawn through the fewest bodies.
pub(crate) fn elbow(
    p: &Project,
    sheet: SheetId,
    a: Pt,
    b: Pt,
    old: Option<(WireId, &[Pt])>,
) -> Vec<Pt> {
    elbow_past(p, sheet, a, b, old, &BTreeSet::new())
}
/// `fresh`: pins that just arrived; the old path may lie on one by chance, and that is nothing to keep.
pub(crate) fn elbow_past(
    p: &Project,
    sheet: SheetId,
    a: Pt,
    b: Pt,
    old: Option<(WireId, &[Pt])>,
    fresh: &BTreeSet<Pt>,
) -> Vec<Pt> {
    let pt = |x, y| Pt { x, y };
    let mut c = vec![vec![a, pt(b.x, a.y), b], vec![a, pt(a.x, b.y), b]];
    for i in 1..=8 {
        for d in [i * GRID, -i * GRID] {
            let (x, y) = (a.x + Nm(d), a.y + Nm(d));
            c.push(vec![a, pt(x, a.y), pt(x, b.y), b]);
            c.push(vec![a, pt(a.x, y), pt(b.x, y), b]);
        }
    }
    let was: &[Pt] = old.map_or(&[], |o| o.1);
    let mut ends = vec![a, b];
    if let [first, .., last] = was {
        ends.extend([*first, *last]);
        let mut path = vec![a, pt(a.x, first.y)];
        path.extend(was);
        path.extend([pt(b.x, last.y), b]);
        c.push(path);
    }
    for path in &mut c {
        path.dedup();
    }
    // Only what lies in the box around all candidates can touch one of them.
    let span = |f: fn(&Pt) -> Nm| {
        let v = || c.iter().flatten().map(f);
        (v().min(), v().max())
    };
    let ((x0, x1), (y0, y1)) = (span(|q| q.x), span(|q| q.y));
    let near = |lo: Pt, hi: Pt| {
        Some(hi.x) >= x0 && Some(lo.x) <= x1 && Some(hi.y) >= y0 && Some(lo.y) <= y1
    };
    let crosses = |w: &&Vec<Pt>| {
        w.windows(2).any(|s| {
            near(
                pt(s[0].x.min(s[1].x), s[0].y.min(s[1].y)),
                pt(s[0].x.max(s[1].x), s[0].y.max(s[1].y)),
            )
        })
    };
    let s = p.sheets.get(&sheet);
    let wires: Vec<&Vec<Pt>> = s
        .iter()
        .flat_map(|s| &s.wires)
        .filter(|(k, _)| Some(**k) != old.map(|o| o.0))
        .map(|(_, w)| &w.path)
        .filter(crosses)
        .collect();
    let mut foreign: Vec<Pt> = pins(p, sheet).into_iter().map(|x| x.1).collect();
    foreign.extend(s.iter().flat_map(|s| &s.junctions));
    foreign.extend(wires.iter().copied().flatten());
    foreign.retain(|q| near(*q, *q) && *q != a && *q != b);
    foreign.retain(|q| !ends.contains(q) || fresh.contains(q));
    // Corners of one path that touch another wire, but only where the other path does not pass.
    let corners = |path: &[Pt], other: &[Pt]| {
        path.iter()
            .filter(|q| !ends.contains(q) && !on_wire(**q, other))
            .map(|q| wires.iter().filter(|w| on_wire(*q, w)).count())
            .sum::<usize>()
    };
    let changes = |path: &Vec<Pt>| {
        foreign
            .iter()
            .filter(|q| on_wire(**q, path) != (on_wire(**q, was) && !fresh.contains(q)))
            .count()
            + corners(path, was)
            + corners(was, path)
    };
    let bodies = cc_net::bodies(p, sheet);
    let price = |path: &Vec<Pt>| (changes(path), cc_net::bodies_crossed(&bodies, path));
    let best = c
        .into_iter()
        .map(|path| (price(&path), path))
        .min_by_key(|x| x.0);
    let Some((cost, path)) = best else {
        return Vec::new();
    };
    if cost == (0, 0) {
        return path;
    }
    // Nothing simple fits: look for a way around, and for one that keeps the old path between its ends.
    let skip: BTreeSet<WireId> = old.iter().map(|o| o.0).collect();
    let way = |a: Pt, b: Pt| {
        if a == b {
            Some(vec![a])
        } else {
            cc_net::route_wire(p, sheet, a, b, &skip)
        }
    };
    let mut more = Vec::from_iter(way(a, b));
    if let [first, .., last] = was
        && let (Some(mut head), Some(tail)) = (way(a, *first), way(*last, b))
    {
        head.extend(was);
        head.extend(tail);
        head.dedup();
        more.push(head);
    }
    let more = more.into_iter().map(|path| (price(&path), path));
    let more = more.min_by_key(|x| x.0).filter(|x| x.0 < cost);
    more.map_or(path, |x| x.1)
}
/// Edits the symbol and pulls the wires attached to it to the new pin positions.
fn edit_symbol(next: &mut Arc<Project>, id: SymbolId, f: impl FnOnce(&mut Symbol)) -> Res<Value> {
    let sheet = sheet_of(next, id)?;
    let nets = cc_net::extract(next).0;
    let p = Arc::make_mut(next);
    let before = pins(p, sheet);
    if let Some(s) = p
        .sheets
        .get_mut(&sheet)
        .and_then(|s| s.symbols.get_mut(&id))
    {
        f(s);
    }
    follow(p, sheet, before, |r| r.symbol == id);
    let cut = disconnected(p, &nets, sheet, id)?;
    let mut out = json!({});
    if !cut.is_empty() {
        out["disconnected"] = json!(cut);
    }
    if let Some(names) = joined(p, &nets) {
        out["joined"] = json!(names);
    }
    Ok(out)
}
/// Nets that became one, by name.
fn joined(p: &Project, before: &[cc_net::Net]) -> Option<Vec<NetName>> {
    let (_, nets) = shift::mixed(before, &cc_net::extract(p).0)?;
    Some(nets.into_iter().map(|i| before[i].name.clone()).collect())
}
/// Moves the symbol. If the short new wires would join nets, it tries the longer ones that keep the nets as they are.
fn move_symbol(next: &mut Arc<Project>, q: MoveSymbol) -> Res<Value> {
    let sheet = sheet_of(next, q.id)?;
    let mut careful = next.clone();
    let from = next.sheets[&sheet].symbols[&q.id].at;
    let out = edit_symbol(next, q.id, |s| s.at = q.to)?;
    let by = q.to - from;
    if !out["joined"].is_null()
        && shift::shift(&mut careful, &[(vec![Item::Symbol(sheet, q.id)], by)]).is_ok()
    {
        *next = careful;
        return Ok(json!({}));
    }
    Ok(out)
}
/// The model knows these fields in lower case; KiCad and people also write "Value" and "Footprint".
pub(crate) fn field_key(key: String) -> String {
    const KNOWN: [&str; 5] = ["designator", "dnp", "footprint", "library", "value"];
    let known = KNOWN.iter().find(|k| k.eq_ignore_ascii_case(&key));
    known.map_or(key, |k| k.to_string())
}
/// Pins of the symbol that lost a pin they were connected to, such as "R1.2 from net out". Moving a part off a pin or
/// the middle of a wire is allowed, but it is never silent.
fn disconnected(
    p: &Project,
    before: &[cc_net::Net],
    sheet: SheetId,
    id: SymbolId,
) -> Res<Vec<String>> {
    let after = cc_net::extract(p).0;
    let name = p.sheets.get(&sheet).and_then(|s| s.symbols.get(&id));
    let name = name.map_or("?", |s| s.designator.as_str());
    let uses: BTreeMap<SheetId, Use> = (crate::channels::shown(p, sheet)?.into_iter())
        .map(|u| (u.id, u))
        .collect();
    let mut out = Vec::new();
    for net in before {
        for pin in &net.pins {
            let Some(u) = uses.get(&pin.0).filter(|u| u.symbol(id) == pin.1.symbol) else {
                continue;
            };
            let now = after.iter().find(|n| n.pins.contains(pin));
            if now.is_none_or(|n| net.pins.iter().any(|q| !n.pins.contains(q))) {
                let (suffix, net) = (&u.suffix, &net.name.0);
                out.push(format!("{name}{suffix}.{} from net {net}", pin.1.pin));
            }
        }
    }
    Ok(out)
}
/// Pulls wire ends from where the `moved` pins were (`before`) to where they are now. An end whose pin is gone
/// stays put.
pub(crate) fn follow(
    p: &mut Project,
    sheet: SheetId,
    before: Vec<(PinRef, Pt)>,
    moved: impl Fn(&PinRef) -> bool,
) {
    let at: BTreeMap<PinRef, Pt> = pins(p, sheet).into_iter().collect();
    let (gone, still): (Vec<_>, Vec<_>) = before.into_iter().partition(|(r, _)| moved(r));
    for w in p
        .sheets
        .get_mut(&sheet)
        .into_iter()
        .flat_map(|s| s.wires.values_mut())
    {
        let ends = [w.path.first().copied(), w.path.last().copied()];
        for (end, q) in [&mut w.from, &mut w.to].into_iter().zip(ends) {
            // An end drawn before the pin was there touches it without knowing it.
            if end.is_none() && !still.iter().any(|x| Some(x.1) == q) {
                *end = gone.iter().find(|x| Some(x.1) == q).map(|x| x.0.clone());
            }
            if end
                .as_ref()
                .is_some_and(|r| moved(r) && !at.contains_key(r))
            {
                *end = None;
            }
        }
    }
    let was: BTreeSet<Pt> = gone.iter().chain(&still).map(|x| x.1).collect();
    let fresh = at.iter().filter(|x| moved(x.0)).map(|x| *x.1);
    let fresh: BTreeSet<Pt> = fresh.filter(|q| !was.contains(q)).collect();
    let mut redo = Vec::new();
    for (wid, w) in p.sheets.get(&sheet).iter().flat_map(|s| &s.wires) {
        let end = |r: &Option<PinRef>, old: Option<&Pt>| {
            r.as_ref()
                .filter(|r| moved(r))
                .and_then(|r| at.get(r))
                .or(old)
                .copied()
        };
        if let (Some(a), Some(b)) = (end(&w.from, w.path.first()), end(&w.to, w.path.last()))
            && (Some(&a) != w.path.first() || Some(&b) != w.path.last())
        {
            redo.push((*wid, w.path.clone(), a, b));
        }
    }
    for (wid, old, a, b) in redo {
        let path = elbow_past(p, sheet, a, b, Some((wid, &old)), &fresh);
        if let Some(s) = p.sheets.get_mut(&sheet) {
            if path.len() < 2 {
                s.wires.remove(&wid);
            } else if let Some(w) = s.wires.get_mut(&wid) {
                w.path = path;
            }
        }
    }
}
fn find_pin(p: &Project, name: &str, field: &str) -> Res<(SheetId, PinRef, Pt)> {
    let (des, pin) = name
        .rsplit_once('.')
        .ok_or_else(|| bad(field, "Pin must look like R1.1 (designator.pin); schematic.net joins pins to a net by its name, such as GND"))?;
    for (sheet, s) in &p.sheets {
        for (id, sym) in s.symbols.iter().filter(|(_, x)| x.designator == des) {
            let part = p.shown_part(sym).ok_or_else(|| missing("part"))?;
            let found = part
                .pins
                .iter()
                .find(|x| x.number == pin)
                .or_else(|| part.pins.iter().find(|x| x.name == pin));
            if let Some(x) = found {
                let r = PinRef {
                    symbol: *id,
                    pin: x.number.clone(),
                };
                let at = cc_geom::place(x.at, sym.at, sym.rot, sym.mirror);
                return Ok((*sheet, r, at));
            }
        }
    }
    // The pin may be on a unit that is not on any sheet.
    let part = p.symbols().find(|x| x.1.designator == des);
    let part = part.and_then(|x| p.parts.get(&x.1.part));
    let open =
        part.and_then(|x| Some((x, x.pins.iter().find(|y| y.number == pin || y.name == pin)?)));
    if let Some((part, pin)) = open {
        let unit = part.unit_title(pin.unit);
        let message =
            format!("{name} is on unit {unit}, which is not placed; place that unit first");
        return Err(bad(field, message));
    }
    if let Some(e) = crate::channels::named_channel(p, des, field) {
        return Err(e);
    }
    Err(CommandError {
        field: Some(field.into()),
        ..missing(name)
    })
}
fn designator_used(p: &Project, d: &str) -> bool {
    // R1_CH2 may also be the name that R1 has in a channel.
    let used = |p: &Project| p.symbols().any(|x| x.1.designator == d);
    used(p) || (d.contains('_') && p.has_channels() && used(&p.expanded()))
}
pub(crate) fn check_designator(p: &Project, d: &str, field: &str) -> Res<()> {
    if d.trim().is_empty() {
        return Err(bad(field, "Designator must not be empty"));
    }
    sheets::one_line(field, d)?;
    if designator_used(p, d) {
        return Err(bad(
            field,
            format!("{d} is already in use; choose another designator"),
        ));
    }
    Ok(())
}
/// All symbols of the components these symbols belong to: what is true for a component is true for each of its units.
pub(crate) fn whole(p: &Project, ids: impl IntoIterator<Item = SymbolId>) -> BTreeSet<SymbolId> {
    let leads = p.leads();
    let ids: BTreeSet<SymbolId> = ids.into_iter().collect();
    let wanted: BTreeSet<_> = ids.iter().filter_map(|id| leads.get(id)).collect();
    let all = leads.iter().filter(|x| wanted.contains(x.1)).map(|x| *x.0);
    // One that does not exist stays, so that the command can say so.
    all.chain(ids.iter().copied()).collect()
}
/// May these units of `part` be called `d`? A name in use is fine if it is a component that lacks them.
pub(crate) fn check_join(p: &Project, d: &str, part: PartId, units: &[u8], field: &str) -> Res<()> {
    let own: Vec<&Symbol> = p
        .symbols()
        .map(|x| x.1)
        .filter(|s| s.designator == d)
        .collect();
    let lacks = |s: &&Symbol| s.part == part && s.group().is_some() && !units.contains(&s.unit);
    if own.is_empty() || units.contains(&0) || !own.iter().all(lacks) {
        return check_designator(p, d, field);
    }
    Ok(())
}
/// Gives a component another name, or makes it part of the component that has that name.
pub(crate) fn rename_component(p: &mut Project, id: SymbolId, d: &str, field: &str) -> Res<()> {
    let own = p.component(id);
    let units: Vec<&Symbol> = p
        .symbols()
        .filter(|x| own.contains(&x.0))
        .map(|x| x.1)
        .collect();
    let Some(first) = units.first().filter(|s| s.designator != d) else {
        return Ok(());
    };
    let numbers: Vec<u8> = units.iter().map(|s| s.unit).collect();
    check_join(p, d, first.part, &numbers, field)?;
    // One component has one set of fields: that of the one that is already there.
    let there = p.symbols().find(|x| x.1.designator == d).map(|x| x.0);
    each(p, &own, |s| s.designator = d.into());
    if let Some(there) = there {
        copy_component(p, there, &own);
    }
    Ok(())
}
pub(crate) fn each(p: &mut Project, ids: &[SymbolId], mut f: impl FnMut(&mut Symbol)) {
    let all = p.sheets.values_mut().flat_map(|s| &mut s.symbols);
    all.filter(|x| ids.contains(x.0)).for_each(|x| f(x.1));
}
/// Fields, model and variants of a new unit are those of its component.
pub(crate) fn copy_component(p: &mut Project, from: SymbolId, to: &[SymbolId]) {
    let Some((_, old)) = p.symbols().find(|x| x.0 == from) else {
        return;
    };
    let old = old.clone();
    each(p, to, |s| {
        s.fields.clone_from(&old.fields);
        s.spice_override.clone_from(&old.spice_override);
    });
    // In every channel on its own.
    let pairs: Vec<(SymbolId, Vec<SymbolId>)> = if p.has_channels() {
        let uses = p.uses().into_iter();
        let own = uses.filter(|u| {
            let s = p.sheets.get(&u.drawing);
            s.is_some_and(|s| s.symbols.contains_key(&from))
        });
        own.map(|u| (u.symbol(from), to.iter().map(|id| u.symbol(*id)).collect()))
            .collect()
    } else {
        vec![(from, to.to_vec())]
    };
    for (from, to) in &pairs {
        let own = p.channels.get(from).cloned();
        for id in to {
            match &own {
                Some(f) => p.channels.insert(*id, f.clone()),
                None => p.channels.remove(id),
            };
        }
    }
    for v in p.variants.values_mut() {
        for (from, to) in &pairs {
            let fields = v.fields.get(from).cloned();
            let absent = v.not_fitted.contains(from);
            for id in to {
                match &fields {
                    Some(f) => v.fields.insert(*id, f.clone()),
                    None => v.fields.remove(id),
                };
                if absent {
                    v.not_fitted.insert(*id);
                } else {
                    v.not_fitted.remove(id);
                }
            }
        }
    }
}
fn check_unit(part: &Part, unit: u8) -> Res<()> {
    let n = part.unit_count();
    if unit > n {
        let has = if n == 0 {
            "is in one piece".into()
        } else {
            format!("has {n} units")
        };
        return Err(bad("unit", format!("{} {has}", part.name)));
    }
    Ok(())
}
fn set_unit(next: &mut Arc<Project>, q: SetUnit) -> Res<Value> {
    let own = next.component(q.id);
    let sheet = sheet_of(next, q.id)?;
    let s = &next.sheets[&sheet].symbols[&q.id];
    let part = next.parts.get(&s.part).ok_or_else(|| missing("part"))?;
    check_unit(part, q.unit)?;
    if s.unit == q.unit {
        return Ok(json!({}));
    }
    let taken = |x: (SymbolId, &Symbol)| own.contains(&x.0) && x.1.unit == q.unit;
    if next.symbols().any(taken) {
        let unit = part.unit_title(q.unit);
        return Err(bad(
            "unit",
            format!("{} unit {unit} is already placed", s.designator),
        ));
    }
    if q.unit == 0 && own.len() > 1 {
        let message = "Delete the other units of this component first";
        return Err(bad("unit", message));
    }
    edit_symbol(next, q.id, |s| s.unit = q.unit)
}
pub(crate) fn path_ok(path: &mut Vec<Pt>) -> Res<()> {
    path.dedup();
    if path.len() < 2 {
        return Err(bad("path", "Path needs at least two different points"));
    }
    Ok(())
}
fn place(next: &mut Arc<Project>, q: Place) -> Res<Value> {
    if q.rot.is_some_and(|r| r.0 % 90_000 != 0) {
        let message = "Symbols turn in steps of 90 degrees, and rot is in thousandths of a degree: 90 degrees is 90000";
        return Err(bad("rot", message));
    }
    let p = Arc::make_mut(next);
    // A further unit is of the same part as its component, which may have got a footprint of its own.
    let own = p.symbols().map(|x| x.1);
    let own = own.filter(|s| q.designator.as_ref() == Some(&s.designator));
    let own: Vec<PartId> = own.map(|s| s.part).collect();
    let known = p
        .parts
        .iter()
        .filter(|(id, x)| x.name == q.part || String::from(**id) == q.part)
        .min_by_key(|(id, _)| !own.contains(id))
        .map(|(id, x)| (*id, x.clone()));
    let (pid, part) = match known {
        Some(x) => x,
        None => {
            let installed = crate::parts::installed(&q.part).transpose()?;
            let part = installed
                .or_else(|| samples::parts().into_iter().find(|x| x.name == q.part))
                .ok_or_else(|| CommandError {
                    field: Some("part".into()),
                    ..missing(&q.part)
                })?;
            let id = PartId::new();
            p.parts.insert(id, part.clone());
            (id, part)
        }
    };
    check_unit(&part, q.unit)?;
    let mut sibling = None;
    let designator = match q.designator {
        Some(d) => {
            check_join(p, &d, pid, &[q.unit], "designator")?;
            sibling = p.symbols().find(|x| x.1.designator == d).map(|x| x.0);
            d
        }
        None => (1u32..)
            .map(|n| format!("{}{n}", part.prefix))
            .find(|d| !designator_used(p, d))
            .unwrap_or_default(),
    };
    let names = json!(pin_names(part.pins.iter()));
    let mut fields = part.fields;
    if let Some(v) = q.value {
        fields.insert("value".into(), v);
    }
    let id = SymbolId::new();
    let symbol = Symbol {
        unit: q.unit,
        part: pid,
        designator: designator.clone(),
        at: q.at,
        rot: q.rot.unwrap_or_default(),
        mirror: false,
        fields,
        spice_override: None,
    };
    sheet_mut(p, q.sheet)?.1.symbols.insert(id, symbol);
    if let Some(from) = sibling {
        copy_component(p, from, &[id]);
    }
    let mut out = json!({"id": id, "designator": designator});
    if names != json!({}) {
        out["pins"] = names;
    }
    if q.at.x.0 % GRID != 0 || q.at.y.0 % GRID != 0 {
        out["warning"] = json!("Off the grid of 1270000 nm: pins may not meet wires");
    }
    Ok(out)
}
fn delete(next: &mut Arc<Project>, items: Vec<Item>) -> Res<Value> {
    let p = Arc::make_mut(next);
    let marks: Vec<(SheetId, Pt)> = p
        .sheets
        .iter()
        .flat_map(|(id, s)| s.junctions.iter().chain(&s.no_connects).map(|q| (*id, *q)))
        .filter(|(id, q)| touched(p, *id, *q))
        .collect();
    // The footprint stays with the units that are left, in every channel.
    let flat = p.expanded().into_owned();
    let uses = p.uses();
    let gone: BTreeSet<SymbolId> = items
        .iter()
        .filter_map(|i| match i {
            Item::Symbol(s, id) => Some((*s, *id)),
            _ => None,
        })
        .flat_map(|(s, id)| {
            let own = uses.iter().filter(move |u| u.drawing == s);
            own.map(move |u| u.symbol(id))
        })
        .collect();
    let links = p.board.iter().flat_map(|b| &b.footprints);
    let links = links.filter_map(|(k, f)| Some((*k, f.symbol.filter(|s| gone.contains(s))?)));
    let links: Vec<_> = links
        .filter_map(|(k, s)| {
            Some((
                k,
                flat.component(s).into_iter().find(|x| !gone.contains(x))?,
            ))
        })
        .collect();
    for (k, s) in links {
        if let Some(f) = p.board.as_mut().and_then(|b| b.footprints.get_mut(&k)) {
            f.symbol = Some(s);
        }
    }
    for item in items {
        let gone = match &item {
            Item::Symbol(s, id) => p.sheets.get_mut(s).is_some_and(|s| {
                for w in s.wires.values_mut() {
                    for end in [&mut w.from, &mut w.to] {
                        if end.as_ref().is_some_and(|r| r.symbol == *id) {
                            *end = None;
                        }
                    }
                }
                s.symbols.remove(id).is_some()
            }),
            Item::Wire(s, id) => p
                .sheets
                .get_mut(s)
                .is_some_and(|s| s.wires.remove(id).is_some()),
            Item::Shape(s, id) => p
                .sheets
                .get_mut(s)
                .is_some_and(|s| s.shapes.remove(id).is_some()),
            Item::Sheet(parent, child) => sheets::remove(p, *parent, *child),
            Item::Net(_) | Item::Pad(..) => {
                return Err(bad(
                    "items",
                    "A net or pad cannot be deleted on its own; delete its wires, tracks or footprint",
                ));
            }
            other => p.board.as_mut().is_some_and(|b| match other {
                Item::Footprint(id) => b.footprints.remove(id).is_some(),
                Item::Track(id) => b.tracks.remove(id).is_some(),
                Item::Via(id) => b.vias.remove(id).is_some(),
                Item::Zone(id) => b.zones.remove(id).is_some(),
                Item::BoardShape(id) => b.drawings.remove(id).is_some(),
                _ => false,
            }),
        };
        if !gone {
            return Err(CommandError {
                field: Some("items".into()),
                ..missing(&format!("{item:?}"))
            });
        }
    }
    crate::channels::none_left_behind(p)?;
    // Junctions and no-connect marks go with the last thing they marked.
    for (id, q) in marks {
        if !touched(p, id, q)
            && let Some(s) = p.sheets.get_mut(&id)
        {
            s.junctions.retain(|x| *x != q);
            s.no_connects.retain(|x| *x != q);
        }
    }
    Ok(json!({}))
}
/// Is there a pin, wire or sheet port at the point?
fn touched(p: &Project, sheet: SheetId, q: Pt) -> bool {
    let Some(s) = p.sheets.get(&sheet) else {
        return false;
    };
    s.wires.values().any(|w| on_wire(q, &w.path))
        || pins(p, sheet).iter().any(|x| x.1 == q)
        || s.children.iter().any(|c| c.ports.iter().any(|x| x.1 == q))
}
/// Fills every zone, highest priority first; returns how many.
fn fill_zones(next: &mut Arc<Project>, rev: u64) -> Res<usize> {
    let mut zones: Vec<_> = board(next)?
        .zones
        .iter()
        .filter(|(_, z)| !z.keepout)
        .map(|(id, z)| (std::cmp::Reverse(z.priority), *id, z.layers.clone()))
        .collect();
    zones.sort();
    let count = zones.len();
    for (_, id, layers) in zones {
        let fill = layers
            .into_iter()
            .map(|l| (l, cc_pour::fill(next, id, l)))
            .collect();
        if let Some(z) = board_mut(next)?.zones.get_mut(&id) {
            z.fill = fill;
            z.filled_at = Some(rev);
        }
    }
    Ok(count)
}
/// A pour that covered the whole board covers the new one, too.
fn pours_follow(next: &mut Arc<Project>, old: Option<&[Pt]>) {
    let Some(new) = next.board.as_ref().and_then(outline_ring) else {
        return;
    };
    let whole = |z: &Zone| Some(z.outline.as_slice()) == old && z.outline != new;
    if next.board.iter().any(|b| b.zones.values().any(whole))
        && let Some(b) = &mut Arc::make_mut(next).board
    {
        for z in b.zones.values_mut().filter(|z| whole(z)) {
            z.outline.clone_from(&new);
        }
    }
}
/// The board edge as one ring; pieces that do not close give their bounding box.
fn outline_ring(b: &Board) -> Option<Vec<Pt>> {
    let mut open: Vec<Vec<Pt>> = Vec::new();
    for d in &b.outline {
        match &d.kind {
            DrawingKind::Poly(p) => return Some(p.outer.clone()),
            DrawingKind::Seg(s) => open.push(flatten(s)),
            DrawingKind::Circle { c, r } => {
                let at = |x: i64, y: i64| *c + Pt::new(x * r.0, y * r.0);
                for (a, mid, b) in [
                    (at(1, 0), at(0, 1), at(-1, 0)),
                    (at(-1, 0), at(0, -1), at(1, 0)),
                ] {
                    open.push(flatten(&Seg::Arc { a, mid, b }));
                }
            }
            DrawingKind::Text { .. } => {}
        }
    }
    let pts: Vec<Pt> = open.iter().flatten().copied().collect();
    let mut ring = open.pop()?;
    while let Some(end) = ring.last().copied() {
        let next = open
            .iter()
            .position(|s| s.first() == Some(&end) || s.last() == Some(&end));
        let Some(i) = next else { break };
        let mut s = open.swap_remove(i);
        if s.first() != Some(&end) {
            s.reverse();
        }
        ring.extend(s.into_iter().skip(1));
    }
    if open.is_empty() && ring.len() > 3 && ring.first() == ring.last() {
        ring.pop();
        return Some(ring);
    }
    let (x0, x1) = (
        pts.iter().map(|p| p.x).min()?,
        pts.iter().map(|p| p.x).max()?,
    );
    let (y0, y1) = (
        pts.iter().map(|p| p.y).min()?,
        pts.iter().map(|p| p.y).max()?,
    );
    Some(
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
            .map(|(x, y)| Pt { x, y })
            .to_vec(),
    )
}
fn nets(p: &Project) -> Value {
    let p = p.expanded();
    let names: BTreeMap<SymbolId, &str> = p
        .sheets
        .values()
        .flat_map(|s| &s.symbols)
        .map(|(id, s)| (*id, s.designator.as_str()))
        .collect();
    cc_net::extract(&p)
        .0
        .iter()
        .map(|n| {
            let mut pins: Vec<String> = Vec::new();
            for (_, r) in &n.pins {
                let name = format!("{}.{}", names.get(&r.symbol).unwrap_or(&"?"), r.pin);
                // A pin that every unit shows is one pin.
                if !pins.contains(&name) {
                    pins.push(name);
                }
            }
            json!({"name": n.name, "pins": pins, "is_ground": n.is_ground, "wires": n.wires})
        })
        .collect()
}
/// Names that say more than the number.
fn pin_names<'a>(pins: impl Iterator<Item = &'a Pin>) -> BTreeMap<&'a str, &'a str> {
    pins.filter(|n| !["", "~", n.number.as_str()].contains(&n.name.trim()))
        .map(|n| (n.number.as_str(), n.name.as_str()))
        .collect()
}
fn inspect(p: &Project) -> Value {
    let uses = p.uses();
    let sheets: Vec<Value> = p
        .sheets
        .iter()
        .map(|(id, s)| {
            let all = pins(p, *id);
            let symbols: Vec<Value> = s
                .symbols
                .iter()
                .map(|(k, y)| {
                    let pins: BTreeMap<&str, Pt> = all
                        .iter()
                        .filter(|(r, _)| r.symbol == *k)
                        .map(|(r, at)| (r.pin.as_str(), *at))
                        .collect();
                    let part = p.shown_part(y);
                    let names: BTreeMap<&str, &str> = pin_names(part.iter().flat_map(|x| &x.pins));
                    json!({"id": k, "designator": y.designator, "unit": y.unit, "pin_names": names,
                        "part": p.parts.get(&y.part).map(|x| &x.name), "at": y.at, "rot": y.rot,
                        "mirror": y.mirror, "fields": y.fields, "pins": pins})
                })
                .collect();
            let mut out = json!({"id": id, "name": s.name, "symbols": symbols, "wires": s.wires, "junctions": s.junctions,
                "no_connects": s.no_connects, "children": s.children, "shapes": s.shapes, "paper": s.paper});
            if let Some(of) = s.same_as {
                out["same_as"] = json!(of);
            }
            let own: Vec<&Use> = uses.iter().filter(|u| u.drawing == *id && !u.suffix.is_empty()).collect();
            if !own.is_empty() {
                out["channels"] = own.iter().map(|u| json!({"name": u.name, "designators": format!("*{}", u.suffix)})).collect();
            }
            out
        })
        .collect();
    json!({"name": p.name, "info": p.info, "root": p.root, "sheets": sheets, "nets": nets(p),
        "board": p.board, "classes": p.classes, "rules": p.rules, "analyses": p.analyses})
}
/// `rev`: the revision the session gets if this command succeeds.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, rev: u64, access: &Access) -> Res<Value> {
    if let Some(mut shown) = crate::variants::output(id, next) {
        return run(id, v, &mut shown, rev, access);
    }
    // Names in place of ids, for everyone who does not pick with a mouse.
    let named = crate::agent_ops::resolve(id, v, next)?;
    let edge = match id {
        "board.outline" | "board.outline_path" => next.board.as_ref().and_then(outline_ring),
        _ => None,
    };
    let v = named.as_ref().unwrap_or(v);
    for module in [
        crate::agent_ops::run,
        crate::edit_ops::run,
        crate::board_ops::run,
        crate::parts::run,
        crate::library::run,
        crate::outputs::run,
        crate::panel::run,
        crate::jobs::run,
        crate::import::run,
        crate::variants::run,
        crate::finish::run,
        crate::layout::run,
        crate::sim_ops::run,
        crate::channels::run,
        crate::harness::run,
        crate::integrity::run,
    ] {
        if let Some(r) = module(id, v, next, access) {
            if id == "board.outline_path" && r.is_ok() {
                pours_follow(next, edge.as_deref());
            }
            return r;
        }
    }
    let cancel = &access.cancel;
    let none = || parse::<Empty>(v);
    let mut out = json!({});
    match id {
        "project.new" => {
            none()?;
            let mut p = Project {
                format: io::FORMAT,
                name: UNTITLED.into(),
                ..Default::default()
            };
            ensure_root(&mut p);
            ensure_board(&mut p);
            *next = Arc::new(p);
        }
        "project.sample" => {
            none()?;
            *next = Arc::new(samples::divider());
        }
        "project.open" => {
            let path = access.check_project(&parse::<PathP>(v)?.path)?;
            *next = Arc::new(io::load(&path).map_err(failed)?);
            // Fills are not saved.
            if next.board.as_ref().is_some_and(|b| !b.zones.is_empty()) {
                fill_zones(next, rev)?;
            }
        }
        "project.save" => {
            let q: WriteP = parse(v)?;
            let path = access.check_project(&q.path)?;
            // A board file without a manifest is not ours either.
            for name in ["project.ccraft", "board.json"] {
                may_write(&path.join(name), q.overwrite)?;
            }
            // A project that was never named takes the name of its folder.
            if next.name == UNTITLED
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
            {
                Arc::make_mut(next).name = name.into();
            }
            io::save(next, &path).map_err(failed)?;
        }
        "project.inspect" => {
            none()?;
            out = inspect(next);
        }
        "edit.delete" => {
            let items = parse::<Delete>(v)?.items;
            shift::check_locked(next, &items)?;
            out = delete(next, items)?;
        }
        "schematic.place" => out = place(next, parse(v)?)?,
        "schematic.move" => {
            out = move_symbol(next, parse(v)?)?;
        }
        "schematic.rotate" => {
            let q: SymbolP = parse(v)?;
            out = edit_symbol(next, q.id, |s| s.rot = turn(s.rot))?;
        }
        "schematic.mirror" => {
            let q: SymbolP = parse(v)?;
            out = edit_symbol(next, q.id, |s| s.mirror = !s.mirror)?;
        }
        "schematic.set_unit" => out = set_unit(next, parse(v)?)?,
        "schematic.wire" => {
            let mut q: WireP = parse(v)?;
            path_ok(&mut q.path)?;
            sheets::one_line("net_name", q.net_name.as_deref().unwrap_or_default())?;
            let p = Arc::make_mut(next);
            let sheet = sheet_mut(p, q.sheet)?.0;
            let all = pins(p, sheet);
            let pin = |at: Option<&Pt>| all.iter().find(|x| Some(&x.1) == at).map(|x| x.0.clone());
            let w = Wire {
                from: pin(q.path.first()),
                to: pin(q.path.last()),
                path: q.path,
                net_name: q.net_name.filter(|n| !n.is_empty()),
            };
            let id = WireId::new();
            sheet_mut(p, Some(sheet))?.1.wires.insert(id, w);
            out = json!({"id": id});
        }
        "schematic.connect" => {
            let q: Connect = parse(v)?;
            let (sa, ra, a) = find_pin(next, &q.from, "from")?;
            let (sb, rb, b) = find_pin(next, &q.to, "to")?;
            if sa != sb {
                return Err(bad(
                    "to",
                    "The pins are on different sheets; choose two pins on the same sheet",
                ));
            }
            if a == b {
                return Err(bad(
                    "to",
                    "The pins are at the same point; move one symbol or choose another pin",
                ));
            }
            let nets = cc_net::extract(next).0;
            // In every channel that shows this sheet.
            let uses = crate::channels::shown(next, sa)?;
            let of = |r: &PinRef| -> Vec<(SheetId, PinRef)> {
                let one = |u: &Use| PinRef {
                    symbol: u.symbol(r.symbol),
                    pin: r.pin.clone(),
                };
                uses.iter().map(|u| (u.id, one(u))).collect()
            };
            let own = [of(&ra), of(&rb)].concat();
            let w = Wire {
                path: elbow(next, sa, a, b, None),
                from: Some(ra),
                to: Some(rb),
                net_name: None,
            };
            let id = WireId::new();
            sheet_mut(Arc::make_mut(next), Some(sa))?
                .1
                .wires
                .insert(id, w);
            // The route is ours, so it must not join a net nobody asked for.
            let net_of = |nets: &[cc_net::Net], pin| nets.iter().position(|n| n.pins.contains(pin));
            let after = cc_net::extract(next).0;
            let allowed: BTreeSet<Option<usize>> = own.iter().map(|p| net_of(&nets, p)).collect();
            let mut joined = BTreeSet::new();
            for pin in &own {
                let net = net_of(&after, pin).ok_or_else(|| missing("net of the pins"))?;
                joined.extend(&after[net].pins);
            }
            if allowed.contains(&None) {
                return Err(missing("net of the pins"));
            }
            if let Some(i) = joined
                .iter()
                .map(|p| net_of(&nets, p))
                .find(|n| !allowed.contains(n))
            {
                let other = i.map_or("another net", |i| nets[i].name.0.as_str());
                return Err(err(
                    "blocked",
                    format!(
                        "No clear path: the wire would also join {other}. Draw it with schematic.wire"
                    ),
                ));
            }
            out = json!({"id": id});
        }
        "schematic.set_field" => {
            let mut q: SetField = parse(v)?;
            q.key = field_key(q.key);
            sheet_of(next, q.id)?;
            let p = Arc::make_mut(next);
            if q.key.is_empty() {
                return Err(bad("key", "Field name must not be empty"));
            }
            if q.key == "designator" {
                rename_component(p, q.id, &q.value, "value")?;
            } else {
                let own = p.component(q.id);
                each(p, &own, |s| {
                    s.fields.insert(q.key.clone(), q.value.clone());
                });
                let other = crate::channels::own::hidden(p, &own, &[&q.key]);
                if !other.is_empty() {
                    out["different_in_channel"] = json!(other);
                }
            }
        }
        "schematic.junction" => {
            let q: At = parse(v)?;
            let s = sheet_mut(Arc::make_mut(next), q.sheet)?.1;
            if !s.junctions.contains(&q.at) {
                s.junctions.push(q.at);
            }
        }
        "schematic.no_connect" => {
            let q: At = parse(v)?;
            let s = sheet_mut(Arc::make_mut(next), q.sheet)?.1;
            if !s.no_connects.contains(&q.at) {
                s.no_connects.push(q.at);
            }
        }
        "schematic.sheet_add" => out = sheets::add(next, parse(v)?)?,
        "schematic.sheet_port" => out = sheets::port(next, parse(v)?)?,
        "schematic.sheet_set" => out = sheets::set(next, parse(v)?)?,
        "schematic.port_delete" => out = sheets::delete_port(next, parse(v)?)?,
        "schematic.unmark" => {
            let q: At = parse(v)?;
            let s = sheet_mut(Arc::make_mut(next), q.sheet)?.1;
            let before = s.junctions.len() + s.no_connects.len();
            s.junctions.retain(|p| *p != q.at);
            s.no_connects.retain(|p| *p != q.at);
            if s.junctions.len() + s.no_connects.len() == before {
                return Err(missing("junction or no-connect mark at this point"));
            }
        }
        "net.rename" => out = sheets::rename_net(next, parse(v)?)?,
        "rule.set" => out = rules::set_rule(next, parse(v)?)?,
        "rule.delete" => {
            let q: rules::RuleP = parse(v)?;
            let gone = Arc::make_mut(next).rules.remove(&q.id);
            gone.ok_or_else(|| missing("rule"))?;
        }
        "class.set" => out = rules::set_class(next, parse(v)?)?,
        "class.delete" => {
            let q: rules::ClassP = parse(v)?;
            let gone = Arc::make_mut(next).classes.remove(&q.id);
            gone.ok_or_else(|| missing("net class"))?;
        }
        "net.list" => {
            none()?;
            out = json!({"nets": nets(next)});
        }
        "erc.run" => {
            none()?;
            out = json!({"findings": cc_net::erc(next)});
        }
        "drc.run" => {
            none()?;
            board(next)?;
            out = json!({"findings": cc_drc::Drc::new(next).check(cancel)});
            // No rule is broken by what is missing, so it is said here.
            let open = cc_net::ratsnest(board(next)?);
            let mut nets: Vec<&NetName> = open.iter().map(|x| &x.0).collect();
            nets.dedup();
            nets.truncate(20);
            out["unrouted"] = json!(open.len());
            if !open.is_empty() {
                out["unrouted_first"] = json!(nets);
            }
            if crate::zones_wait(next) {
                out["stale_zones"] = json!(crate::layout::STALE);
            }
            let differs = outputs::differences(next);
            if !differs.is_empty() {
                out["board_differs"] = json!(differs.iter().take(20).collect::<Vec<_>>());
            }
        }
        "board.update_from_schematic" => {
            none()?;
            let p = Arc::make_mut(next);
            ensure_board(p);
            out = json!({"changes": cc_net::update_board(p)});
        }
        "board.outline" => {
            let q: Outline = parse(v)?;
            let ok = 1..=MAX_POINT;
            if !ok.contains(&q.width.0) || !ok.contains(&q.height.0) {
                return Err(bad(
                    "width",
                    "Width and height must be greater than zero and at most 1 m",
                ));
            }
            let (w, h) = (q.width.0, q.height.0);
            let c = [Pt::new(0, 0), Pt::new(w, 0), Pt::new(w, h), Pt::new(0, h)];
            ensure_board(Arc::make_mut(next)).outline = (0..4)
                .map(|i| Drawing {
                    layer: EDGE,
                    width: Nm(100_000),
                    kind: DrawingKind::Seg(Seg::Line {
                        a: c[i],
                        b: c[(i + 1) % 4],
                    }),
                })
                .collect();
            pours_follow(next, edge.as_deref());
        }
        "board.move" => {
            let q: MoveFootprint = parse(v)?;
            footprint(next, q.id)?.at = q.to;
        }
        "board.rotate" => {
            let f = footprint(next, parse::<FootprintP>(v)?.id)?;
            f.rot = turn(f.rot);
        }
        "board.flip" => {
            let f = footprint(next, parse::<FootprintP>(v)?.id)?;
            f.back = !f.back;
        }
        "route.track" => {
            let mut q: TrackP = parse(v)?;
            path_ok(&mut q.path)?;
            copper(next, q.layer)?;
            let width = tracks::width(next, &q)?;
            let b = board_mut(next)?;
            let mut ids = Vec::new();
            for w in q.path.windows(2) {
                let id = TrackId::new();
                ids.push(id);
                b.tracks.insert(
                    id,
                    Track {
                        net: q.net.clone(),
                        layer: q.layer,
                        width,
                        seg: Seg::Line { a: w[0], b: w[1] },
                        locked: false,
                    },
                );
            }
            out = json!({"ids": ids});
        }
        "route.via" => {
            let q: ViaP = parse(v)?;
            let finish = crate::finish::given(&q.finish)?;
            board(next)?;
            let (size, drill) = cc_drc::Drc::new(next)
                .limits_for(q.net.as_ref(), F_CU, q.at)
                .via
                .unwrap_or((Nm(800_000), Nm(400_000)));
            let id = ViaId::new();
            let b = board_mut(next)?;
            // A track that runs through the via ends there, so both parts can be moved on their own.
            let mut halves = Vec::new();
            for t in b
                .tracks
                .values_mut()
                .filter(|t| t.net == q.net && !t.locked)
            {
                let Seg::Line { a, b } = t.seg else { continue };
                if a != q.at && b != q.at && cc_geom::dist_pt_seg(q.at, a, b) <= 1.0 {
                    let mut half = t.clone();
                    half.seg = Seg::Line { a: q.at, b };
                    t.seg = Seg::Line { a, b: q.at };
                    halves.push((TrackId::new(), half));
                }
            }
            b.tracks.extend(halves);
            let via = Via {
                net: q.net,
                at: q.at,
                size,
                drill,
                from: F_CU,
                to: B_CU,
                locked: false,
                finish,
            };
            b.vias.insert(id, via);
            out = json!({"id": id});
        }
        "route.push" => out = tracks::push(next, parse(v)?)?,
        "route.pair" => out = tracks::pair(next, parse(v)?)?,
        "route.tune" => out = tracks::tune(next, parse(v)?)?,
        "route.auto" => {
            out = auto::run(next, parse(v)?, rev, cancel)?;
        }
        "route.unroute" => {
            none()?;
            let b = board_mut(next)?;
            b.tracks.retain(|_, t| t.locked);
            b.vias.retain(|_, t| t.locked);
        }
        "pour.create" => {
            let q: Pour = parse(v)?;
            copper(next, q.layer)?;
            board_ops::known(board(next)?, &q.net, "net")?;
            let outline = outline_ring(board(next)?).ok_or_else(|| {
                err(
                    "no_outline",
                    "The board has no outline; run board.outline first",
                )
            })?;
            let id = ZoneId::new();
            let zone = Zone {
                net: Some(q.net),
                layers: vec![q.layer],
                outline,
                priority: 0,
                keepout: false,
                fill: Default::default(),
                filled_at: None,
            };
            board_mut(next)?.zones.insert(id, zone);
            out = json!({"id": id});
        }
        "pour.fill" => {
            none()?;
            out = json!({"zones": fill_zones(next, rev)?});
        }
        "library.part_save" => out = library::part_save(next, parse(v)?)?,
        "library.import_kicad" => {
            out = library::import_kicad(next, access.check(&parse::<PathP>(v)?.path)?)?
        }
        "export.gerber" => {
            let q: WriteP = parse(v)?;
            let dir = access.check(&q.path)?;
            let files = cc_fab::gerbers(next).map_err(failed)?;
            let state = outputs::State::of(next, &cc_drc::Drc::new(next), access)?;
            out = outputs::write_folder(access, &dir, files, &[], q.overwrite)?;
            state.tell(&mut out);
        }
        "export.kicad_pcb" => out = outputs::kicad(parse(v)?, next, access)?,
        _ => {
            return Err(err(
                "unknown_command",
                format!("Unknown command: {id}. Check the id against the command list"),
            ));
        }
    }
    Ok(out)
}
fn turn(a: Angle) -> Angle {
    Angle((a.0.rem_euclid(360_000) + 90_000) % 360_000)
}
