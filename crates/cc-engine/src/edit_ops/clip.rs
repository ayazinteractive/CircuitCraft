//! The clipboard: part of a project as JSON. It can come from anywhere, so nothing in it is trusted.
use super::shift::{around, bounds, slide_board, slide_sheet, snap};
use super::*;
use crate::run::{copper, ensure_board, on_wire, pins};

/// 16 MiB, as for an MCP message.
const MAX_SIZE: usize = 16 * 1024 * 1024;
const MAX_SHEETS: usize = 1000;
const MAX_PARTS: usize = 5000;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clip {
    format: u32,
    /// The root sheet of the project it was copied from: names such as "N001" mean nothing in another one.
    from: SheetId,
    sheet: Sheet,
    /// Child sheets of `sheet`, at every level.
    sheets: BTreeMap<SheetId, Sheet>,
    parts: BTreeMap<PartId, Part>,
    board: Board,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    harnesses: cc_net::Harnesses,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    own: Vec<Own>,
}
/// What a part has of its own in one channel.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Own {
    /// The use of the copied sheet, whether it is the first, and the way down from it: boxes with their channel.
    on: SheetId,
    first: bool,
    way: Vec<(usize, u16)>,
    /// As it is drawn.
    symbol: SymbolId,
    fields: BTreeMap<String, String>,
}
pub enum Spot {
    /// Where the top left corner goes.
    At(Pt),
    By(Pt),
}
fn wrong(message: impl Into<String>) -> CommandError {
    bad("clip", message)
}
fn fits(v: &Value) -> Res<()> {
    if v.to_string().len() > MAX_SIZE {
        return Err(wrong(
            "The selection is larger than 16 MiB; copy it in parts",
        ));
    }
    Ok(())
}
pub fn read(v: Value) -> Res<Clip> {
    fits(&v)?;
    let mut clip: Clip =
        serde_json::from_value(v).map_err(|e| wrong(format!("Not a clip from edit.copy: {e}")))?;
    check(&clip)?;
    drop_teardrops(&mut clip);
    Ok(clip)
}
/// `route.teardrops` makes them again.
fn drop_teardrops(c: &mut Clip) {
    c.board.zones.retain(|_, z| z.priority < cc_drc::TEARDROP);
}
pub fn copy(p: &Project, items: &[Item]) -> Res<Value> {
    let v = json!(pick(p, items)?);
    fits(&v)?;
    Ok(json!({"clip": v}))
}
pub fn duplicate(next: &mut Arc<Project>, items: &[Item], by: Pt) -> Res<Value> {
    let sheet = Selection::new(next, items)?.sheets.into_keys().next();
    let clip = pick(next, items)?;
    paste(next, clip, Spot::By(by), sheet)
}
fn pick(p: &Project, items: &[Item]) -> Res<Clip> {
    let sel = Selection::new(p, items)?;
    if sel.sheets.len() > 1 {
        return Err(bad("items", "Copy from one sheet at a time"));
    }
    let mut clip = Clip {
        format: io::FORMAT,
        from: p.root,
        sheet: Sheet::default(),
        sheets: BTreeMap::new(),
        parts: BTreeMap::new(),
        board: Board::default(),
        harnesses: BTreeMap::new(),
        own: Vec::new(),
    };
    if let Some((k, on)) = sel.sheets.iter().next()
        && let Some(s) = p.sheets.get(k)
    {
        let mut out = Sheet {
            name: s.name.clone(),
            children: s.children.clone(),
            ..Default::default()
        };
        out.children.retain(|c| on.boxes.contains(&c.sheet));
        let keep = |k: &SymbolId| on.symbols.contains(k);
        out.symbols = part_of(&s.symbols, keep);
        out.wires = part_of(&s.wires, |k| on.wires.contains(k));
        out.shapes = part_of(&s.shapes, |k| on.shapes.contains(k));
        let own: HashSet<Pt> = pins(p, *k)
            .into_iter()
            .filter(|(r, _)| keep(&r.symbol))
            .map(|x| x.1)
            .collect();
        let marked = |q: &&Pt| own.contains(q) || out.wires.values().any(|w| on_wire(**q, &w.path));
        out.junctions = s.junctions.iter().filter(marked).copied().collect();
        let open = s.no_connects.iter().filter(|q| own.contains(q));
        out.no_connects = open.copied().collect();
        let mut todo: Vec<SheetId> = on.boxes.iter().copied().collect();
        while let Some(id) = todo.pop() {
            if let Some(s) = p.sheets.get(&id)
                && clip.sheets.insert(id, s.clone()).is_none()
            {
                todo.extend(s.children.iter().map(|c| c.sheet));
            }
        }
        clip.sheet = out;
        clip.own = own_values(p, *k, on);
        let inside = Project {
            sheets: (clip.sheets.iter().map(|(k, s)| (*k, s.clone())))
                .chain([(*k, clip.sheet.clone())])
                .collect(),
            harnesses: p.harnesses.clone(),
            ..Default::default()
        };
        clip.harnesses = crate::harness::in_use(&inside);
    }
    let symbols = clip.sheets.values().chain([&clip.sheet]);
    for y in symbols.flat_map(|s| s.symbols.values()) {
        if let Some(x) = p.parts.get(&y.part) {
            clip.parts.insert(y.part, x.clone());
        }
    }
    if let Some(b) = &p.board {
        clip.board = Board {
            footprints: part_of(&b.footprints, |k| sel.footprints.contains(k)),
            tracks: part_of(&b.tracks, |k| sel.tracks.contains(k)),
            vias: part_of(&b.vias, |k| sel.vias.contains(k)),
            zones: part_of(&b.zones, |k| sel.zones.contains(k)),
            drawings: part_of(&b.drawings, |k| sel.shapes.contains(k)),
            ..Default::default()
        };
        // A footprint goes with any unit of its component that is copied.
        for f in clip.board.footprints.values_mut() {
            let own = f.symbol.map(|s| p.component(s)).unwrap_or_default();
            let mut own = own.into_iter();
            f.symbol = own
                .find(|s| clip.sheet.symbols.contains_key(s))
                .or(f.symbol);
        }
        for z in clip.board.zones.values_mut() {
            z.fill.clear();
            z.filled_at = None;
        }
    }
    drop_teardrops(&mut clip);
    if clip.sheet == Sheet::default() && clip.board == Board::default() {
        return Err(bad(
            "items",
            "Teardrops are not copied; route.teardrops makes them again",
        ));
    }
    Ok(clip)
}
/// Boxes are counted as they are in the clip: only the copied ones.
fn own_values(p: &Project, sheet: SheetId, on: &shift::Picked) -> Vec<Own> {
    let mut out = Vec::new();
    if p.channels.is_empty() {
        return out;
    }
    let children = p.sheets.get(&sheet).map_or(&[][..], |s| &s.children);
    let copied = children.iter().enumerate();
    let copied = copied.filter(|c| on.boxes.contains(&c.1.sheet));
    let place: BTreeMap<usize, usize> = copied.enumerate().map(|(i, c)| (c.0, i)).collect();
    let uses = p.uses();
    for (n, top) in uses.iter().filter(|u| u.drawing == sheet).enumerate() {
        for (mut way, u) in crate::channels::below(&uses, top.id) {
            if let Some(first) = way.first_mut() {
                let Some(i) = place.get(&first.0) else {
                    continue;
                };
                first.0 = *i;
            }
            let drawn = p.sheets.get(&u.drawing);
            for k in drawn.iter().flat_map(|s| s.symbols.keys()) {
                if way.is_empty() && !on.symbols.contains(k) {
                    continue;
                }
                if let Some(f) = p.channels.get(&u.symbol(*k)) {
                    out.push(Own {
                        on: top.id,
                        first: n == 0,
                        way: way.clone(),
                        symbol: *k,
                        fields: f.clone(),
                    });
                }
            }
        }
    }
    out
}
fn part_of<K: Ord + Copy, V: Clone>(
    all: &BTreeMap<K, V>,
    keep: impl Fn(&K) -> bool,
) -> BTreeMap<K, V> {
    let some = all.iter().filter(|x| keep(x.0));
    some.map(|(k, v)| (*k, v.clone())).collect()
}
/// What the model's types cannot say: everything referred to exists, and nothing has an impossible size.
fn check(c: &Clip) -> Res<()> {
    if c.format != io::FORMAT {
        return Err(wrong(
            "This clip was made by another version of CircuitCraft",
        ));
    }
    if c.sheets.len() > MAX_SHEETS || c.parts.len() > MAX_PARTS {
        return Err(wrong(format!(
            "At most {MAX_SHEETS} child sheets and {MAX_PARTS} parts fit in one clip"
        )));
    }
    let no = |e: CommandError| wrong(e.message);
    for part in c.parts.values() {
        crate::library::check(part).map_err(no)?;
        crate::rules::free_name("clip", &part.name, std::iter::empty())?;
    }
    for f in c.board.footprints.values() {
        let part = Part {
            footprint: Some(f.footprint.clone()),
            ..Default::default()
        };
        crate::library::check(&part).map_err(no)?;
    }
    for s in c.sheets.values().chain([&c.sheet]) {
        if s.symbols.values().any(|y| !c.parts.contains_key(&y.part)) {
            return Err(wrong("A symbol's part is missing from the clip"));
        }
        if s.wires.values().any(|w| w.path.len() < 2) {
            return Err(wrong("A wire needs at least two points"));
        }
        if s.children
            .iter()
            .any(|x| x.size.x.0 <= 0 || x.size.y.0 <= 0)
        {
            return Err(wrong("A sheet box has no size"));
        }
        for d in s.shapes.values() {
            check_drawing(&d.kind, d.width).map_err(no)?;
        }
    }
    let b = &c.board;
    for d in b.drawings.values() {
        check_drawing(&d.kind, d.width).map_err(no)?;
    }
    let bad_via = |v: &Via| v.drill.0 <= 0 || v.size <= v.drill;
    if b.tracks.values().any(|t| t.width.0 <= 0)
        || b.vias.values().any(bad_via)
        || b.zones
            .values()
            .any(|z| z.outline.len() < 3 || z.layers.is_empty())
    {
        return Err(wrong("A track, via or zone has no size"));
    }
    Ok(())
}
/// A name `cc_net` makes up for a net without a label.
fn made_up(net: &str) -> bool {
    let digits = net.strip_prefix('N').unwrap_or_default();
    digits.len() >= 3 && digits.bytes().all(|b| b.is_ascii_digit())
}
pub fn paste(
    next: &mut Arc<Project>,
    clip: Clip,
    spot: Spot,
    sheet: Option<SheetId>,
) -> Res<Value> {
    // The clip as a project of its own: its bounds and its sheet tree are read with the same code.
    let mut clip = clip;
    crate::harness::adopt(next, std::mem::take(&mut clip.harnesses))?;
    let own = std::mem::take(&mut clip.own);
    let inside: BTreeSet<SheetId> = clip.sheets.keys().copied().collect();
    // Another use of a sheet that is not in the clip stays one, if that sheet is here.
    let mut again: BTreeMap<SheetId, SheetId> = BTreeMap::new();
    for (id, s) in &mut clip.sheets {
        if let Some(of) = s.same_as.filter(|of| !inside.contains(of)) {
            if clip.from != next.root || !next.sheets.contains_key(&of) {
                return Err(wrong(format!(
                    "{} is another use of a sheet that is not here; copy that sheet too",
                    s.name
                )));
            }
            s.same_as = None;
            again.insert(*id, of);
        }
    }
    let top = SheetId::new();
    let mut from = Project {
        root: top,
        sheets: clip.sheets,
        parts: clip.parts,
        board: Some(clip.board),
        ..Default::default()
    };
    from.sheets.insert(top, clip.sheet);
    io::check_tree(&from).map_err(wrong)?;
    let items = everything(&from, top);
    if items.is_empty() {
        return Err(wrong("The clip is empty"));
    }
    let sel = Selection::new(&from, &items)?;
    let corner = |board: bool| {
        let on = |i: &&Item| {
            let sheet = matches!(
                i,
                Item::Symbol(..) | Item::Wire(..) | Item::Shape(..) | Item::Sheet(..)
            );
            sheet != board
        };
        let boxes = items.iter().filter(on).filter_map(|i| bounds(&from, i));
        boxes.reduce(around).map(|b| b.0).unwrap_or_default()
    };
    let (on_sheet, on_board) = match spot {
        Spot::By(by) => (by, by),
        Spot::At(at) => {
            let d = at - corner(false);
            // Whole grid steps, so pins that were on the grid stay on it.
            (Pt::new(snap(d.x.0), snap(d.y.0)), at - corner(true))
        }
    };
    let p = Arc::make_mut(next);
    let known = |p: &Project| -> HashSet<NetName> {
        cc_net::extract(p).0.into_iter().map(|n| n.name).collect()
    };
    let mut nets = if sel.on_board() {
        known(p)
    } else {
        HashSet::new()
    };
    let mut names = Names::default();
    let symbols = p.sheets.values().flat_map(|s| s.symbols.values());
    names.used.extend(symbols.map(|y| y.designator.clone()));
    let flat = p.expanded();
    // R1_CH2 may also be the name that R1 has in a channel.
    names
        .used
        .extend(flat.symbols().map(|x| x.1.designator.clone()));
    drop(flat);
    let placed = p.board.iter().flat_map(|b| b.footprints.values());
    for f in placed {
        names.used.insert(f.designator.clone());
        nets.extend(f.nets.values().cloned());
    }

    let mut out = Vec::new();
    let mut symbol_ids: BTreeMap<SymbolId, (SymbolId, String)> = BTreeMap::new();
    if let Some(on) = sel.sheets.get(&top) {
        let target = sheet_mut(p, sheet)?.0;
        let part_ids = add_parts(p, std::mem::take(&mut from.parts));
        let mut root = from.sheets.remove(&top).unwrap_or_default();
        slide_sheet(&mut root, on, on_sheet)?;
        // The marks move with everything else.
        for q in root.junctions.iter_mut().chain(&mut root.no_connects) {
            *q = *q + on_sheet;
        }
        // Only sheets that hang below the pasted boxes; anything else in the clip is ignored.
        let mut sheet_ids: BTreeMap<SheetId, SheetId> = BTreeMap::new();
        let mut todo: Vec<SheetId> = on.boxes.iter().copied().collect();
        while let Some(id) = todo.pop() {
            if sheet_ids.insert(id, SheetId::new()).is_none() {
                todo.extend(from.sheets[&id].children.iter().map(|c| c.sheet));
            }
        }
        let mut sheets = vec![(target, root)];
        let mut taken: HashSet<String> = p.sheets.values().map(|s| s.name.to_lowercase()).collect();
        for (old, new) in &sheet_ids {
            if let Some(mut s) = from.sheets.remove(old) {
                let base = crate::rules::free_name("clip", &s.name, std::iter::empty())?;
                crate::sheets::no_slash("clip", &base)?;
                s.name = cc_net::unique_name(&base, &mut taken);
                sheets.push((*new, s));
            }
        }
        let mut order: Vec<(SymbolId, &Symbol)> = sheets
            .iter()
            .flat_map(|(_, s)| s.symbols.iter().map(|(k, y)| (*k, y)))
            .collect();
        // R2 before R10, so the copies come in the order of the originals.
        order.sort_by_key(|(k, y)| (y.designator.len(), &y.designator, *k));
        // Units that were one component stay one.
        let mut groups: HashMap<(PartId, &str), (String, Vec<u8>)> = HashMap::new();
        for (id, y) in order {
            let mut new = || rename(&mut names, &y.designator, p.parts.get(&part_ids[&y.part]));
            let name = match y.group() {
                None => new(),
                Some(g) => {
                    let e = groups.entry(g).or_default();
                    if e.0.is_empty() || e.1.contains(&y.unit) {
                        *e = (new(), Vec::new());
                    }
                    e.1.push(y.unit);
                    e.0.clone()
                }
            };
            if symbol_ids.insert(id, (SymbolId::new(), name)).is_some() {
                return Err(wrong("Two symbols have the same id"));
            }
        }
        let boxes = p.sheets.get(&target).map_or(0, |s| s.children.len());
        let mut fresh: BTreeMap<SheetId, SheetId> = BTreeMap::new();
        for (old, of) in again {
            if let Some(new) = sheet_ids.get(&old) {
                fresh.insert(*new, of);
            }
        }
        for (id, s) in sheets {
            let to = if id == target {
                sheet_mut(p, Some(target))?.1
            } else {
                p.sheets.entry(id).or_insert(Sheet {
                    name: s.name,
                    paper: s.paper,
                    apart: s.apart,
                    same_as: match s.same_as {
                        Some(of) => sheet_ids.get(&of).copied(),
                        None => fresh.get(&id).copied(),
                    },
                    ..Default::default()
                })
            };
            for (k, mut y) in s.symbols {
                let (new, name) = &symbol_ids[&k];
                y.part = part_ids[&y.part];
                y.designator.clone_from(name);
                to.symbols.insert(*new, y);
                if id == target {
                    out.push(Item::Symbol(target, *new));
                }
            }
            for mut w in s.wires.into_values() {
                for end in [&mut w.from, &mut w.to] {
                    *end = end.take().and_then(|r| {
                        let symbol = symbol_ids.get(&r.symbol)?.0;
                        Some(PinRef { symbol, ..r })
                    });
                }
                let new = WireId::new();
                to.wires.insert(new, w);
                if id == target {
                    out.push(Item::Wire(target, new));
                }
            }
            for d in s.shapes.into_values() {
                let new = ShapeId::new();
                to.shapes.insert(new, d);
                if id == target {
                    out.push(Item::Shape(target, new));
                }
            }
            for mut c in s.children {
                c.sheet = sheet_ids[&c.sheet];
                if id == target {
                    out.push(Item::Sheet(target, c.sheet));
                }
                to.children.push(c);
            }
            to.junctions.extend(s.junctions);
            to.no_connects.extend(s.no_connects);
        }
        p.check_channels().map_err(wrong)?;
        let uses = if own.is_empty() { Vec::new() } else { p.uses() };
        for top in uses.iter().filter(|u| u.drawing == target) {
            let below = crate::channels::below(&uses, top.id);
            // The same channel has its own values; in another place the first one is the pattern.
            let known = own.iter().any(|x| x.on == top.id);
            for x in &own {
                if x.on != top.id && (known || !x.first || x.way.is_empty()) {
                    continue;
                }
                let mut way = x.way.clone();
                if let Some(first) = way.first_mut() {
                    first.0 = first.0.saturating_add(boxes);
                }
                let Some(u) = below.get(&way) else { continue };
                let id = symbol_ids.get(&x.symbol).map_or(x.symbol, |k| k.0);
                let there = p.sheets.get(&u.drawing);
                if there.is_some_and(|s| s.symbols.contains_key(&id)) {
                    p.channels.insert(u.symbol(id), x.fields.clone());
                }
            }
        }
    }
    if sel.on_board()
        && let Some(mut b) = from.board
    {
        slide_board(&mut b, &sel, on_board)?;
        ensure_board(p);
        let layers = b
            .tracks
            .values()
            .map(|t| t.layer)
            .chain(b.vias.values().flat_map(|v| [v.from, v.to]))
            .chain(b.zones.values().flat_map(|z| z.layers.iter().copied()));
        for l in layers.collect::<BTreeSet<LayerId>>() {
            copper(p, l).map_err(|_| {
                wrong(format!(
                    "The board has no copper layer {}; add it first",
                    l.0
                ))
            })?;
        }
        nets.extend(known(p).into_iter().filter(|n| !made_up(&n.0)));
        let same = clip.from == p.root;
        let exists = |n: &NetName| nets.contains(n) && (same || !made_up(&n.0));
        let to = ensure_board(p);
        for mut f in b.footprints.into_values() {
            let link = f.symbol.and_then(|s| symbol_ids.get(&s));
            f.designator = match link {
                Some((_, name)) => name.clone(),
                None => rename(&mut names, &f.designator, None),
            };
            f.symbol = link.map(|x| x.0);
            f.nets.retain(|_, n| exists(n));
            let id = FootprintId::new();
            to.footprints.insert(id, f);
            out.push(Item::Footprint(id));
        }
        for mut t in b.tracks.into_values() {
            t.net = t.net.filter(exists);
            let id = TrackId::new();
            to.tracks.insert(id, t);
            out.push(Item::Track(id));
        }
        for mut v in b.vias.into_values() {
            v.net = v.net.filter(exists);
            let id = ViaId::new();
            to.vias.insert(id, v);
            out.push(Item::Via(id));
        }
        for mut z in b.zones.into_values() {
            z.net = z.net.filter(exists);
            z.filled_at = None;
            let id = ZoneId::new();
            to.zones.insert(id, z);
            out.push(Item::Zone(id));
        }
        for d in b.drawings.into_values() {
            let id = ShapeId::new();
            to.drawings.insert(id, d);
            out.push(Item::BoardShape(id));
        }
    }
    Ok(json!({"items": out}))
}
fn everything(p: &Project, sheet: SheetId) -> Vec<Item> {
    let mut out = Vec::new();
    if let Some(s) = p.sheets.get(&sheet) {
        out.extend(s.symbols.keys().map(|k| Item::Symbol(sheet, *k)));
        out.extend(s.wires.keys().map(|k| Item::Wire(sheet, *k)));
        out.extend(s.shapes.keys().map(|k| Item::Shape(sheet, *k)));
        out.extend(s.children.iter().map(|c| Item::Sheet(sheet, c.sheet)));
    }
    if let Some(b) = &p.board {
        out.extend(b.footprints.keys().map(|k| Item::Footprint(*k)));
        out.extend(b.tracks.keys().map(|k| Item::Track(*k)));
        out.extend(b.vias.keys().map(|k| Item::Via(*k)));
        out.extend(b.zones.keys().map(|k| Item::Zone(*k)));
        out.extend(b.drawings.keys().map(|k| Item::BoardShape(*k)));
    }
    out
}
/// Keeps a designator that is free here, otherwise takes the next number.
fn rename(names: &mut Names, old: &str, part: Option<&Part>) -> String {
    if !open(old, part) && names.used.insert(old.into()) {
        return old.into();
    }
    names.free(stem(old, part))
}
/// Uses the project's own copy of a part when it is the same one. Part names stay unique, except for power ports,
/// whose name is the net.
fn add_parts(p: &mut Project, parts: BTreeMap<PartId, Part>) -> BTreeMap<PartId, PartId> {
    let mut taken: HashSet<String> = p.parts.values().map(|x| x.name.to_lowercase()).collect();
    let mut ids = BTreeMap::new();
    for (old, mut part) in parts {
        let same = p.parts.get(&old).filter(|x| **x == part).map(|_| old);
        let same = same.or_else(|| p.parts.iter().find(|x| *x.1 == part).map(|x| *x.0));
        let id = same.unwrap_or_else(|| {
            if part.prefix != "#PWR" {
                part.name = cc_net::unique_name(&part.name, &mut taken);
            }
            let id = PartId::new();
            p.parts.insert(id, part);
            id
        });
        ids.insert(old, id);
    }
    ids
}
