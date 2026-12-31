//! Command bodies. `next` changes only through `Arc::make_mut`; on error the caller discards it.
use crate::{Access, CommandError};
use cc_model::*;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

type Res<T> = Result<T, CommandError>;
const GRID: i64 = 1_270_000;
/// 1 km; keeps geometry math from overflowing.
const MAX_COORD: f64 = 1e12;

pub fn err(code: &str, message: impl Into<String>) -> CommandError {
    CommandError {
        code: code.into(),
        message: message.into(),
        field: None,
    }
}
fn bad(field: &str, message: impl Into<String>) -> CommandError {
    CommandError {
        field: Some(field.into()),
        ..err("invalid_params", message)
    }
}
fn failed(e: impl std::fmt::Display) -> CommandError {
    err("failed", e.to_string())
}
fn missing(what: &str) -> CommandError {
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
fn cancelled(c: &Cancel) -> Res<()> {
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
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct $n { $($(#[$m])* $f: $t),* }
)* } }
params! {
    Empty {}
    PathP { path: PathBuf }
    WriteP { path: PathBuf, #[serde(default)] overwrite: bool }
    Delete { items: Vec<Item> }
    Place { part: String, at: Pt, rot: Option<Angle>, designator: Option<String>, value: Option<String>, sheet: Option<SheetId> }
    MoveSymbol { id: SymbolId, to: Pt }
    SymbolP { id: SymbolId }
    WireP { path: Vec<Pt>, net_name: Option<String>, sheet: Option<SheetId> }
    Connect { from: String, to: String }
    SetField { id: SymbolId, key: String, value: String }
    At { at: Pt }
    Outline { width: Nm, height: Nm }
    MoveFootprint { id: FootprintId, to: Pt }
    FootprintP { id: FootprintId }
    TrackP { layer: LayerId, net: Option<NetName>, path: Vec<Pt>, width: Option<Nm> }
    ViaP { at: Pt, net: Option<NetName> }
    Auto { nets: Option<Vec<NetName>>, #[serde(default)] seed: u64 }
    Pour { net: NetName, layer: LayerId }
    Sim { analysis: Option<Analysis> }
    Query { query: String }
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
fn ensure_board(p: &mut Project) -> &mut Board {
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
fn board(p: &Project) -> Res<&Board> {
    p.board.as_ref().ok_or_else(|| {
        err(
            "no_board",
            "The project has no board; run board.update_from_schematic or board.outline first",
        )
    })
}
fn board_mut(p: &mut Arc<Project>) -> Res<&mut Board> {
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
fn copper(p: &Project, layer: LayerId) -> Res<()> {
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
fn sheet_of(p: &Project, id: SymbolId) -> Res<SheetId> {
    p.sheets
        .iter()
        .find(|(_, s)| s.symbols.contains_key(&id))
        .map(|(k, _)| *k)
        .ok_or_else(|| missing("symbol"))
}
fn sheet_mut(p: &mut Project, id: Option<SheetId>) -> Res<(SheetId, &mut Sheet)> {
    ensure_root(p);
    let id = id.unwrap_or(p.root);
    let s = p.sheets.get_mut(&id).ok_or_else(|| missing("sheet"))?;
    Ok((id, s))
}
/// Every pin on the sheet with its world position.
fn pins(p: &Project, sheet: SheetId) -> Vec<(PinRef, Pt)> {
    let Some(s) = p.sheets.get(&sheet) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, sym) in &s.symbols {
        for pin in p.parts.get(&sym.part).iter().flat_map(|x| &x.pins) {
            let r = PinRef {
                symbol: *id,
                pin: pin.number.clone(),
            };
            out.push((r, cc_geom::place(pin.at, sym.at, sym.rot, sym.mirror)));
        }
    }
    out
}
fn on_wire(p: Pt, path: &[Pt]) -> bool {
    path.contains(&p)
        || path
            .windows(2)
            .any(|w| cc_geom::strictly_inside(p, w[0], w[1]))
}
/// Orthogonal wire from a to b; the candidate touching the fewest foreign pins and wires (L first, then Z).
fn elbow(p: &Project, sheet: SheetId, a: Pt, b: Pt, skip: Option<WireId>) -> Vec<Pt> {
    let pt = |x, y| Pt { x, y };
    let mut c = vec![vec![a, pt(b.x, a.y), b], vec![a, pt(a.x, b.y), b]];
    for i in 1..=8 {
        for d in [i * GRID, -i * GRID] {
            let (x, y) = (a.x + Nm(d), a.y + Nm(d));
            c.push(vec![a, pt(x, a.y), pt(x, b.y), b]);
            c.push(vec![a, pt(a.x, y), pt(b.x, y), b]);
        }
    }
    for path in &mut c {
        path.dedup();
    }
    let foreign: Vec<Pt> = pins(p, sheet)
        .into_iter()
        .map(|x| x.1)
        .filter(|q| *q != a && *q != b)
        .collect();
    let wires: Vec<&Vec<Pt>> = p
        .sheets
        .get(&sheet)
        .iter()
        .flat_map(|s| &s.wires)
        .filter(|(k, _)| Some(**k) != skip)
        .map(|(_, w)| &w.path)
        .collect();
    let hits = |path: &Vec<Pt>| {
        foreign.iter().filter(|q| on_wire(**q, path)).count()
            + wires
                .iter()
                .map(|w| {
                    w.iter()
                        .filter(|q| **q != a && **q != b && on_wire(**q, path))
                        .count()
                        + path
                            .iter()
                            .filter(|q| **q != a && **q != b && on_wire(**q, w))
                            .count()
                })
                .sum::<usize>()
    };
    c.into_iter().min_by_key(hits).unwrap_or_default()
}
/// Edits the symbol and pulls the wires attached to it to the new pin positions.
fn edit_symbol(next: &mut Arc<Project>, id: SymbolId, f: impl FnOnce(&mut Symbol)) -> Res<Value> {
    let sheet = sheet_of(next, id)?;
    let p = Arc::make_mut(next);
    if let Some(s) = p
        .sheets
        .get_mut(&sheet)
        .and_then(|s| s.symbols.get_mut(&id))
    {
        f(s);
    }
    let at: BTreeMap<PinRef, Pt> = pins(p, sheet).into_iter().collect();
    let mut redo = Vec::new();
    for (wid, w) in p.sheets.get(&sheet).iter().flat_map(|s| &s.wires) {
        let end = |r: &Option<PinRef>, old: Option<&Pt>| {
            r.as_ref()
                .filter(|r| r.symbol == id)
                .and_then(|r| at.get(r))
                .or(old)
                .copied()
        };
        if let (Some(a), Some(b)) = (end(&w.from, w.path.first()), end(&w.to, w.path.last()))
            && (Some(&a) != w.path.first() || Some(&b) != w.path.last())
        {
            redo.push((*wid, a, b));
        }
    }
    for (wid, a, b) in redo {
        let path = elbow(p, sheet, a, b, Some(wid));
        if let Some(s) = p.sheets.get_mut(&sheet) {
            if path.len() < 2 {
                s.wires.remove(&wid);
            } else if let Some(w) = s.wires.get_mut(&wid) {
                w.path = path;
            }
        }
    }
    Ok(json!({}))
}
fn find_pin(p: &Project, name: &str, field: &str) -> Res<(SheetId, PinRef, Pt)> {
    let (des, pin) = name
        .rsplit_once('.')
        .ok_or_else(|| bad(field, "Pin must look like R1.1 (designator.pin)"))?;
    for (sheet, s) in &p.sheets {
        for (id, sym) in s.symbols.iter().filter(|(_, x)| x.designator == des) {
            let part = p.parts.get(&sym.part).ok_or_else(|| missing("part"))?;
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
    Err(CommandError {
        field: Some(field.into()),
        ..missing(name)
    })
}
fn designator_used(p: &Project, d: &str) -> bool {
    p.sheets
        .values()
        .flat_map(|s| s.symbols.values())
        .any(|s| s.designator == d)
}
fn check_designator(p: &Project, d: &str, field: &str) -> Res<()> {
    if d.trim().is_empty() {
        return Err(bad(field, "Designator must not be empty"));
    }
    if designator_used(p, d) {
        return Err(bad(
            field,
            format!("{d} is already in use; choose another designator"),
        ));
    }
    Ok(())
}
fn path_ok(path: &mut Vec<Pt>) -> Res<()> {
    path.dedup();
    if path.len() < 2 {
        return Err(bad("path", "Path needs at least two different points"));
    }
    Ok(())
}
fn place(next: &mut Arc<Project>, q: Place) -> Res<Value> {
    let p = Arc::make_mut(next);
    let known = p
        .parts
        .iter()
        .find(|(id, x)| x.name == q.part || String::from(**id) == q.part)
        .map(|(id, x)| (*id, x.clone()));
    let (pid, part) = match known {
        Some(x) => x,
        None => {
            let part = samples::parts()
                .into_iter()
                .find(|x| x.name == q.part)
                .ok_or_else(|| CommandError {
                    field: Some("part".into()),
                    ..missing(&q.part)
                })?;
            let id = PartId::new();
            p.parts.insert(id, part.clone());
            (id, part)
        }
    };
    let designator = match q.designator {
        Some(d) => {
            check_designator(p, &d, "designator")?;
            d
        }
        None => (1u32..)
            .map(|n| format!("{}{n}", part.prefix))
            .find(|d| !designator_used(p, d))
            .unwrap_or_default(),
    };
    let mut fields = part.fields;
    if let Some(v) = q.value {
        fields.insert("value".into(), v);
    }
    let id = SymbolId::new();
    let symbol = Symbol {
        part: pid,
        designator: designator.clone(),
        at: q.at,
        rot: q.rot.unwrap_or_default(),
        mirror: false,
        fields,
        spice_override: None,
    };
    sheet_mut(p, q.sheet)?.1.symbols.insert(id, symbol);
    Ok(json!({"id": id, "designator": designator}))
}
fn delete(next: &mut Arc<Project>, items: Vec<Item>) -> Res<Value> {
    let p = Arc::make_mut(next);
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
    Ok(json!({}))
}
fn outline_ring(b: &Board) -> Option<Vec<Pt>> {
    let mut pts = Vec::new();
    for d in &b.outline {
        match &d.kind {
            DrawingKind::Poly(p) => return Some(p.outer.clone()),
            DrawingKind::Seg(Seg::Line { a, b }) => pts.extend([*a, *b]),
            DrawingKind::Seg(Seg::Arc { a, mid, b }) => pts.extend([*a, *mid, *b]),
            DrawingKind::Circle { c, r } => {
                pts.extend([*c + Pt { x: *r, y: *r }, *c - Pt { x: *r, y: *r }])
            }
            DrawingKind::Text { .. } => {}
        }
    }
    // shortcut: an outline built from lines becomes its bounding box; chain the lines when a non-rectangular board is needed.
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
fn deck(p: &Project, a: Option<Analysis>) -> Res<String> {
    let a = a
        .or_else(|| p.analyses.values().next().cloned())
        .unwrap_or(Analysis::Op);
    cc_spice::deck(p, &a).map_err(|f| {
        let m: Vec<_> = f.into_iter().map(|f| f.message).collect();
        err("deck", m.join("; "))
    })
}
fn nets(p: &Project) -> Value {
    let names: BTreeMap<SymbolId, &str> = p
        .sheets
        .values()
        .flat_map(|s| &s.symbols)
        .map(|(id, s)| (*id, s.designator.as_str()))
        .collect();
    cc_net::extract(p)
        .0
        .iter()
        .map(|n| {
            let pins: Vec<String> = n
                .pins
                .iter()
                .map(|(_, r)| format!("{}.{}", names.get(&r.symbol).unwrap_or(&"?"), r.pin))
                .collect();
            json!({"name": n.name, "pins": pins, "is_ground": n.is_ground, "wires": n.wires})
        })
        .collect()
}
fn inspect(p: &Project) -> Value {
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
                    json!({"id": k, "designator": y.designator,
                        "part": p.parts.get(&y.part).map(|x| &x.name), "at": y.at, "rot": y.rot,
                        "mirror": y.mirror, "fields": y.fields, "pins": pins})
                })
                .collect();
            json!({"id": id, "name": s.name, "symbols": symbols, "wires": s.wires, "junctions": s.junctions})
        })
        .collect();
    json!({"name": p.name, "root": p.root, "sheets": sheets, "nets": nets(p),
        "board": p.board, "classes": p.classes, "rules": p.rules, "analyses": p.analyses})
}
fn import_kicad(next: &mut Arc<Project>, path: PathBuf) -> Res<Value> {
    let text = std::fs::read_to_string(&path).map_err(failed)?;
    let parts = if path.extension().is_some_and(|e| e == "kicad_mod") {
        let f = cc_kicad::parse_footprint(&text).map_err(failed)?;
        vec![Part {
            name: f.name.clone(),
            prefix: "U".into(),
            footprint: Some(f),
            ..Default::default()
        }]
    } else {
        cc_kicad::parse_symbols(&text).map_err(failed)?
    };
    let p = Arc::make_mut(next);
    let mut out = Vec::new();
    for part in parts {
        if p.parts.values().any(|x| x.name == part.name) {
            return Err(err(
                "exists",
                format!("Part already exists: {}. Nothing was imported", part.name),
            ));
        }
        let id = PartId::new();
        out.push(json!({"id": id, "name": part.name, "pins": part.pins.len()}));
        p.parts.insert(id, part);
    }
    Ok(json!({"parts": out}))
}

/// `rev`: the revision the session gets if this command succeeds.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, rev: u64, access: &Access) -> Res<Value> {
    let cancel = &access.cancel;
    let none = || parse::<Empty>(v);
    let mut out = json!({});
    match id {
        "project.new" => {
            none()?;
            let mut p = Project {
                format: 1,
                name: "Untitled".into(),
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
            let path = access.check(&parse::<PathP>(v)?.path)?;
            *next = Arc::new(io::load(&path).map_err(failed)?);
        }
        "project.save" => {
            let q: WriteP = parse(v)?;
            let path = access.check(&q.path)?;
            may_write(&path.join("project.ccraft"), q.overwrite)?;
            io::save(next, &path).map_err(failed)?;
        }
        "project.inspect" => {
            none()?;
            out = inspect(next);
        }
        "edit.delete" => out = delete(next, parse::<Delete>(v)?.items)?,
        "schematic.place" => out = place(next, parse(v)?)?,
        "schematic.move" => {
            let q: MoveSymbol = parse(v)?;
            out = edit_symbol(next, q.id, |s| s.at = q.to)?;
        }
        "schematic.rotate" => {
            let q: SymbolP = parse(v)?;
            out = edit_symbol(next, q.id, |s| s.rot = turn(s.rot))?;
        }
        "schematic.mirror" => {
            let q: SymbolP = parse(v)?;
            out = edit_symbol(next, q.id, |s| s.mirror = !s.mirror)?;
        }
        "schematic.wire" => {
            let mut q: WireP = parse(v)?;
            path_ok(&mut q.path)?;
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
            out = json!({"id": id});
        }
        "schematic.set_field" => {
            let q: SetField = parse(v)?;
            let sheet = sheet_of(next, q.id)?;
            let p = Arc::make_mut(next);
            let same = p.sheets[&sheet].symbols[&q.id].designator == q.value;
            if q.key == "designator" && !same {
                check_designator(p, &q.value, "value")?;
            }
            if q.key.is_empty() {
                return Err(bad("key", "Field name must not be empty"));
            }
            if let Some(s) = sheet_mut(p, Some(sheet))?.1.symbols.get_mut(&q.id) {
                if q.key == "designator" {
                    s.designator = q.value;
                } else {
                    s.fields.insert(q.key, q.value);
                }
            }
        }
        "schematic.junction" => {
            let q: At = parse(v)?;
            let s = sheet_mut(Arc::make_mut(next), None)?.1;
            if !s.junctions.contains(&q.at) {
                s.junctions.push(q.at);
            }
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
        }
        "board.update_from_schematic" => {
            none()?;
            let p = Arc::make_mut(next);
            ensure_board(p);
            out = json!({"changes": cc_net::update_board(p)});
        }
        "board.outline" => {
            let q: Outline = parse(v)?;
            if q.width.0 <= 0 || q.height.0 <= 0 {
                return Err(bad("width", "Width and height must be greater than zero"));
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
            let width = q.width.unwrap_or_else(|| {
                cc_drc::Drc::new(next)
                    .limits_for(q.net.as_ref(), q.layer, q.path[0])
                    .width
                    .map_or(Nm(250_000), |w| w.1)
            });
            if width.0 <= 0 {
                return Err(bad("width", "Width must be greater than zero"));
            }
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
            board(next)?;
            let (size, drill) = cc_drc::Drc::new(next)
                .limits_for(q.net.as_ref(), F_CU, q.at)
                .via
                .unwrap_or((Nm(800_000), Nm(400_000)));
            let id = ViaId::new();
            let via = Via {
                net: q.net,
                at: q.at,
                size,
                drill,
                from: F_CU,
                to: B_CU,
                locked: false,
            };
            board_mut(next)?.vias.insert(id, via);
            out = json!({"id": id});
        }
        "route.auto" => {
            let q: Auto = parse(v)?;
            board(next)?;
            let r = cc_route::autoroute(
                next,
                &cc_route::RouteRequest {
                    scope: q
                        .nets
                        .map_or(cc_route::RouteScope::All, cc_route::RouteScope::Nets),
                    seed: q.seed,
                    via_cost: 10,
                    max_passes: 20,
                },
                &mut |_| {},
                cancel,
            );
            cancelled(cancel)?;
            out = json!({"tracks": r.tracks.len(), "vias": r.vias.len(), "failed": r.failed});
            let b = board_mut(next)?;
            b.tracks
                .extend(r.tracks.into_iter().map(|t| (TrackId::new(), t)));
            b.vias.extend(r.vias.into_iter().map(|t| (ViaId::new(), t)));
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
            let mut zones: Vec<_> = board(next)?
                .zones
                .iter()
                .filter(|(_, z)| !z.keepout)
                .map(|(id, z)| (std::cmp::Reverse(z.priority), *id, z.layers.clone()))
                .collect();
            zones.sort();
            out = json!({"zones": zones.len()});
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
        }
        "sim.deck" => out = json!({"deck": deck(next, parse::<Sim>(v)?.analysis)?}),
        "sim.run" => {
            let d = deck(next, parse::<Sim>(v)?.analysis)?;
            let r = cc_spice::run(&d, cancel);
            cancelled(cancel)?;
            let r = r.map_err(failed)?;
            out = json!({"axis": r.axis, "x": r.x, "vectors": r.vectors, "phase": r.phase});
        }
        "library.search" => {
            let q = parse::<Query>(v)?.query.to_lowercase();
            let mut found: BTreeMap<String, Value> = BTreeMap::new();
            let library = samples::parts().into_iter().map(|x| (x.name.clone(), x));
            let own = next
                .parts
                .iter()
                .map(|(id, x)| (String::from(*id), x.clone()));
            for (id, x) in library.chain(own) {
                if x.name.to_lowercase().contains(&q) {
                    let row = json!({"id": id, "name": x.name, "pins": x.pins.len()});
                    found.insert(x.name, row);
                }
            }
            out = json!({"parts": found.into_values().collect::<Vec<_>>()});
        }
        "library.import_kicad" => {
            out = import_kicad(next, access.check(&parse::<PathP>(v)?.path)?)?
        }
        "export.gerber" => {
            let q: WriteP = parse(v)?;
            let dir = access.check(&q.path)?;
            let files = cc_fab::gerbers(next).map_err(failed)?;
            for (name, _) in &files {
                may_write(&dir.join(name), q.overwrite)?;
            }
            std::fs::create_dir_all(&dir).map_err(failed)?;
            let mut names = Vec::new();
            for (name, bytes) in files {
                std::fs::write(dir.join(&name), bytes).map_err(failed)?;
                names.push(name);
            }
            out = json!({"files": names});
        }
        "export.kicad_pcb" => {
            let q: WriteP = parse(v)?;
            let path = access.check(&q.path)?;
            may_write(&path, q.overwrite)?;
            let text = cc_kicad::write_pcb(next).map_err(failed)?;
            std::fs::write(path, text).map_err(failed)?;
        }
        "export.bom" => {
            none()?;
            out = json!({"csv": cc_fab::bom_csv(next)});
        }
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
