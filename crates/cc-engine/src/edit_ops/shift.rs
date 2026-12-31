//! Moving a selection. Wires to the rest of the sheet stay attached, and no net is joined or cut.
use super::*;
use crate::run::{GRID, MAX_POINT, elbow, elbow_past, on_wire, pins};

/// Items of one sheet.
#[derive(Default)]
pub struct Picked {
    pub symbols: BTreeSet<SymbolId>,
    pub wires: BTreeSet<WireId>,
    pub shapes: BTreeSet<ShapeId>,
    pub boxes: BTreeSet<SheetId>,
}
#[derive(Default)]
pub struct Selection {
    pub sheets: BTreeMap<SheetId, Picked>,
    pub footprints: BTreeSet<FootprintId>,
    pub tracks: BTreeSet<TrackId>,
    pub vias: BTreeSet<ViaId>,
    pub zones: BTreeSet<ZoneId>,
    pub shapes: BTreeSet<ShapeId>,
}
impl Selection {
    /// Fails on an empty list, on nets and pads, and on items that do not exist.
    pub fn new(p: &Project, items: &[Item]) -> Res<Selection> {
        if items.is_empty() {
            return Err(bad("items", "Give at least one item"));
        }
        let mut out = Selection::default();
        for item in items {
            let found = match item {
                Item::Symbol(k, _) | Item::Wire(k, _) | Item::Shape(k, _) | Item::Sheet(k, _) => {
                    p.sheets.get(k).is_some_and(|s| {
                        let on = out.sheets.entry(*k).or_default();
                        match item {
                            Item::Symbol(_, id) => {
                                on.symbols.insert(*id);
                                s.symbols.contains_key(id)
                            }
                            Item::Wire(_, id) => {
                                on.wires.insert(*id);
                                s.wires.contains_key(id)
                            }
                            Item::Shape(_, id) => {
                                on.shapes.insert(*id);
                                s.shapes.contains_key(id)
                            }
                            Item::Sheet(_, id) => {
                                on.boxes.insert(*id);
                                s.children.iter().any(|c| c.sheet == *id)
                            }
                            _ => false,
                        }
                    })
                }
                Item::Net(_) | Item::Pad(..) => {
                    return Err(bad(
                        "items",
                        "A net or pad is not an item of its own; use its wires, tracks or footprint",
                    ));
                }
                other => p.board.as_ref().is_some_and(|b| match other {
                    Item::Footprint(id) => {
                        out.footprints.insert(*id);
                        b.footprints.contains_key(id)
                    }
                    Item::Track(id) => {
                        out.tracks.insert(*id);
                        b.tracks.contains_key(id)
                    }
                    Item::Via(id) => {
                        out.vias.insert(*id);
                        b.vias.contains_key(id)
                    }
                    Item::Zone(id) => {
                        out.zones.insert(*id);
                        b.zones.contains_key(id)
                    }
                    Item::BoardShape(id) => {
                        out.shapes.insert(*id);
                        b.drawings.contains_key(id)
                    }
                    _ => false,
                }),
            };
            if !found {
                return Err(CommandError {
                    field: Some("items".into()),
                    ..missing(&format!("{item:?}"))
                });
            }
        }
        Ok(out)
    }
    pub fn on_board(&self) -> bool {
        !(self.footprints.is_empty()
            && self.tracks.is_empty()
            && self.vias.is_empty()
            && self.zones.is_empty()
            && self.shapes.is_empty())
    }
    /// How many drawing areas the items are on: sheets and the board.
    pub fn spaces(&self) -> usize {
        self.sheets.len() + usize::from(self.on_board())
    }
}
/// Refuses if a footprint, track or via among the items is locked, and says which.
pub fn check_locked(p: &Project, items: &[Item]) -> Res<()> {
    let Some(b) = &p.board else { return Ok(()) };
    let on = |net: &Option<NetName>| {
        net.as_ref()
            .map_or(String::new(), |n| format!(" on net {}", n.0))
    };
    let names: BTreeSet<String> = items
        .iter()
        .filter_map(|item| match item {
            Item::Footprint(id) => {
                let f = b.footprints.get(id).filter(|f| f.locked)?;
                Some(f.designator.clone())
            }
            Item::Track(id) => {
                let t = b.tracks.get(id).filter(|t| t.locked)?;
                Some(format!("a track{}", on(&t.net)))
            }
            Item::Via(id) => {
                let v = b.vias.get(id).filter(|v| v.locked)?;
                Some(format!("a via{}", on(&v.net)))
            }
            _ => None,
        })
        .collect();
    if names.is_empty() {
        return Ok(());
    }
    let names: Vec<String> = names.into_iter().collect();
    Err(CommandError {
        field: Some("items".into()),
        ..err(
            "locked",
            format!("Locked: {}. Unlock with edit.lock first", names.join(", ")),
        )
    })
}

/// The nearest grid line.
pub fn snap(v: i64) -> i64 {
    (v + GRID / 2).div_euclid(GRID) * GRID
}
fn points(kind: &mut DrawingKind) -> Vec<&mut Pt> {
    match kind {
        DrawingKind::Seg(s) => seg_points(s),
        DrawingKind::Circle { c, .. } => vec![c],
        DrawingKind::Poly(q) => {
            let holes = q.holes.iter_mut().flatten();
            q.outer.iter_mut().chain(holes).collect()
        }
        DrawingKind::Text { at, .. } => vec![at],
    }
}
fn seg_points(s: &mut Seg) -> Vec<&mut Pt> {
    match s {
        Seg::Line { a, b } => vec![a, b],
        Seg::Arc { a, mid, b } => vec![a, mid, b],
    }
}
fn slide<'a>(points: impl IntoIterator<Item = &'a mut Pt>, by: Pt) -> Res<()> {
    let limit = -MAX_POINT..=MAX_POINT;
    for q in points {
        *q = *q + by;
        if !limit.contains(&q.x.0) || !limit.contains(&q.y.0) {
            return Err(bad(
                "by",
                "An item would end up more than 1 m from the origin",
            ));
        }
    }
    Ok(())
}
/// Moves the items themselves; nothing follows.
pub fn slide_sheet(s: &mut Sheet, on: &Picked, by: Pt) -> Res<()> {
    let symbols = s.symbols.iter_mut().filter(|x| on.symbols.contains(x.0));
    slide(symbols.map(|x| &mut x.1.at), by)?;
    let wires = s.wires.iter_mut().filter(|x| on.wires.contains(x.0));
    slide(wires.flat_map(|x| &mut x.1.path), by)?;
    let shapes = s.shapes.iter_mut().filter(|x| on.shapes.contains(x.0));
    slide(shapes.flat_map(|x| points(&mut x.1.kind)), by)?;
    for c in s
        .children
        .iter_mut()
        .filter(|c| on.boxes.contains(&c.sheet))
    {
        slide([&mut c.at], by)?;
        slide(c.ports.iter_mut().map(|x| &mut x.1), by)?;
    }
    Ok(())
}
/// Moves the whole drawing to the middle of the paper if a part of it lies outside the frame.
pub fn onto_paper(p: &mut Project, sheet: SheetId) -> Res<bool> {
    let pins = pins(p, sheet);
    let Some(s) = p.sheets.get_mut(&sheet) else {
        return Err(missing("sheet"));
    };
    let Some(page) = paper_size(&s.paper) else {
        return Ok(false);
    };
    let all = Picked {
        symbols: s.symbols.keys().copied().collect(),
        wires: s.wires.keys().copied().collect(),
        shapes: s.shapes.keys().copied().collect(),
        boxes: s.children.iter().map(|c| c.sheet).collect(),
    };
    let mut at: Vec<Pt> = pins.into_iter().map(|x| x.1).collect();
    at.extend(s.symbols.values().map(|y| y.at));
    at.extend(s.wires.values().flat_map(|w| w.path.iter().copied()));
    at.extend(s.children.iter().flat_map(|c| [c.at, c.at + c.size]));
    for d in s.shapes.values_mut() {
        at.extend(points(&mut d.kind).into_iter().map(|q| *q));
    }
    let span = |f: fn(&Pt) -> i64| {
        let v = at.iter().map(f);
        Some((v.clone().min()?, v.max()?))
    };
    let (Some(x), Some(y)) = (span(|q| q.x.0), span(|q| q.y.0)) else {
        return Ok(false);
    };
    const EDGE: i64 = 10_000_000;
    let fits = |(lo, hi): (i64, i64), size: Nm| lo >= EDGE && hi <= size.0 - EDGE;
    if fits(x, page.x) && fits(y, page.y) {
        return Ok(false);
    }
    let step = |(lo, hi): (i64, i64), size: Nm| {
        ((size.0 - lo - hi) as f64 / 2.0 / GRID as f64).round() as i64 * GRID
    };
    let by = Pt::new(step(x, page.x), step(y, page.y));
    slide_sheet(s, &all, by)?;
    slide(s.junctions.iter_mut().chain(&mut s.no_connects), by)?;
    Ok(by != Pt::default())
}
pub fn slide_board(b: &mut Board, on: &Selection, by: Pt) -> Res<()> {
    let f = b.footprints.iter_mut();
    let f = f.filter(|x| on.footprints.contains(x.0));
    slide(f.map(|x| &mut x.1.at), by)?;
    let t = b.tracks.iter_mut().filter(|x| on.tracks.contains(x.0));
    slide(t.flat_map(|x| seg_points(&mut x.1.seg)), by)?;
    let v = b.vias.iter_mut().filter(|x| on.vias.contains(x.0));
    slide(v.map(|x| &mut x.1.at), by)?;
    let z = b.zones.iter_mut().filter(|x| on.zones.contains(x.0));
    slide(z.flat_map(|x| &mut x.1.outline), by)?;
    let d = b.drawings.iter_mut().filter(|x| on.shapes.contains(x.0));
    slide(d.flat_map(|x| points(&mut x.1.kind)), by)
}

/// Runs the steps in order; the nets must be the same afterwards.
pub fn shift(next: &mut Arc<Project>, steps: &[(Vec<Item>, Pt)]) -> Res<Value> {
    let mut why = None;
    for tidy in [true, false] {
        let mut work = next.clone();
        for (items, by) in steps {
            let on = Selection::new(&work, items)?;
            if *by == Pt::default() {
                continue;
            }
            let p = Arc::make_mut(&mut work);
            for (sheet, on) in &on.sheets {
                shift_sheet(p, *sheet, on, *by, tidy)?;
            }
            if on.on_board()
                && let Some(b) = &mut p.board
            {
                slide_board(b, &on, *by)?;
            }
        }
        match same_nets(next, &work) {
            Ok(()) => {
                *next = work;
                return Ok(json!({}));
            }
            Err(e) => why = Some(e),
        }
    }
    why.map_or(Ok(json!({})), Err)
}
/// Drops corners on a straight run unless another wire meets them.
fn straighten(path: &mut Vec<Pt>, others: &[&[Pt]]) {
    path.dedup();
    let mut i = 1;
    while i + 1 < path.len() {
        let q = path[i];
        if cc_geom::strictly_inside(q, path[i - 1], path[i + 1])
            && !others.iter().any(|w| on_wire(q, w))
        {
            path.remove(i);
        } else {
            i += 1;
        }
    }
}
/// `tidy`: wires that reach from the selection to the rest get a new short path. Otherwise they keep the old one and
/// grow a new piece, which loses nothing that touched them on the way.
fn shift_sheet(p: &mut Project, sheet: SheetId, on: &Picked, by: Pt, tidy: bool) -> Res<()> {
    let pin_at = pins(p, sheet);
    let Some(s) = p.sheets.get(&sheet) else {
        return Err(missing("sheet"));
    };
    let (mut moving, mut fixed) = (HashSet::new(), HashSet::new());
    let ports = s.children.iter().flat_map(|c| {
        let mine = on.boxes.contains(&c.sheet);
        c.ports.iter().map(move |x| (mine, x.1))
    });
    let own = pin_at
        .iter()
        .map(|(r, q)| (on.symbols.contains(&r.symbol), *q));
    for (mine, q) in own.chain(ports) {
        if mine { &mut moving } else { &mut fixed }.insert(q);
    }
    // A wire that hangs on the selection with both ends is part of it.
    let mut picked = Picked {
        symbols: on.symbols.clone(),
        shapes: on.shapes.clone(),
        boxes: on.boxes.clone(),
        wires: on.wires.clone(),
    };
    loop {
        let mine: Vec<&[Pt]> = picked
            .wires
            .iter()
            .filter_map(|w| Some(s.wires.get(w)?.path.as_slice()))
            .collect();
        let hangs = |q: Option<&Pt>| {
            q.is_some_and(|q| moving.contains(q) || mine.iter().any(|w| on_wire(*q, w)))
        };
        let more: Vec<WireId> = s
            .wires
            .iter()
            .filter(|(id, _)| !picked.wires.contains(id))
            .filter(|(_, w)| hangs(w.path.first()) && hangs(w.path.last()))
            .map(|x| *x.0)
            .collect();
        if more.is_empty() {
            break;
        }
        picked.wires.extend(more);
    }
    let (mine, theirs): (Vec<_>, Vec<_>) = s
        .wires
        .iter()
        .map(|(id, w)| (*id, w.path.clone()))
        .partition(|x| picked.wires.contains(&x.0));
    let corners = s.wires.values().flat_map(|w| &w.path);
    let spots: BTreeSet<Pt> = moving
        .iter()
        .chain(&fixed)
        .chain(corners)
        .chain(&s.junctions)
        .copied()
        .collect();
    let on_any = |q: Pt, wires: &[(WireId, Vec<Pt>)]| wires.iter().any(|w| on_wire(q, &w.1));
    // Where the selection touches the rest: either loose wire ends follow, or a new piece of wire spans the gap.
    let (mut pull, mut gaps) = (BTreeSet::new(), BTreeSet::new());
    for q in spots {
        let touches =
            (moving.contains(&q) || on_any(q, &mine)) && (fixed.contains(&q) || on_any(q, &theirs));
        if !touches {
            continue;
        }
        let held = theirs
            .iter()
            .any(|(_, w)| on_wire(q, w) && w.first() != Some(&q) && w.last() != Some(&q));
        if held || fixed.contains(&q) {
            gaps.insert(q);
        } else {
            pull.insert(q);
        }
    }
    let Some(s) = p.sheets.get_mut(&sheet) else {
        return Err(missing("sheet"));
    };
    slide_sheet(s, &picked, by)?;
    let along = |q: &&mut Pt| (moving.contains(q) || on_any(**q, &mine)) && !gaps.contains(q);
    slide(s.junctions.iter_mut().filter(along), by)?;
    let marks = s.no_connects.iter_mut();
    slide(
        marks.filter(|q| moving.contains(q) && !fixed.contains(q)),
        by,
    )?;

    let put = |p: &mut Project, id: WireId, mut path: Vec<Pt>| {
        let Some(s) = p.sheets.get_mut(&sheet) else {
            return;
        };
        let others = s.wires.iter().filter(|x| *x.0 != id);
        let others: Vec<&[Pt]> = others.map(|x| x.1.path.as_slice()).collect();
        straighten(&mut path, &others);
        if path.len() < 2 {
            s.wires.remove(&id);
        } else if let Some(w) = s.wires.get_mut(&id) {
            w.path = path;
        }
    };
    let fresh = moving
        .iter()
        .map(|q| *q + by)
        .filter(|q| !moving.contains(q));
    let fresh: BTreeSet<Pt> = fresh.filter(|q| !fixed.contains(q)).collect();
    for (id, old) in &theirs {
        let (Some(a), Some(b)) = (old.first(), old.last()) else {
            continue;
        };
        let end = |q: &Pt| if pull.contains(q) { *q + by } else { *q };
        if pull.contains(a) || pull.contains(b) {
            let path = if tidy {
                elbow_past(p, sheet, end(a), end(b), Some((*id, old)), &fresh)
            } else {
                let own = Some((*id, &[][..]));
                let mut path = elbow(p, sheet, end(a), *a, own);
                path.extend(old);
                path.append(&mut elbow(p, sheet, *b, end(b), own));
                path
            };
            put(p, *id, path);
        }
    }
    for q in gaps {
        let ends_here = |w: &&(WireId, Vec<Pt>)| w.1.first() == Some(&q) || w.1.last() == Some(&q);
        let wire = mine.iter().find(ends_here);
        let Some((id, old)) = wire.or_else(|| theirs.iter().find(ends_here)) else {
            let path = elbow(p, sheet, q, q + by, None);
            let w = Wire {
                path,
                from: None,
                to: None,
                net_name: None,
            };
            if let Some(s) = p.sheets.get_mut(&sheet) {
                s.wires.insert(WireId::new(), w);
            }
            continue;
        };
        let Some(w) = p.sheets.get(&sheet).and_then(|s| s.wires.get(id)) else {
            continue;
        };
        let mut path = w.path.clone();
        let last = old.first() != Some(&q);
        if last {
            path.reverse();
        }
        // The new piece runs from `q` for a wire that moved, and to where the selection went for one that did not.
        let (from, to) = if wire.is_some() {
            let alone =
                !moving.contains(&q) && mine.iter().filter(|w| on_wire(q, &w.1)).count() == 1;
            if tidy && alone && path.len() > 2 {
                path.remove(0);
            }
            (q, path[0])
        } else {
            (q + by, q)
        };
        let mut new = elbow(p, sheet, from, to, Some((*id, &[])));
        new.append(&mut path);
        if last {
            new.reverse();
        }
        put(p, *id, new);
    }
    Ok(())
}
fn members(n: &cc_net::Net) -> impl Iterator<Item = (SheetId, Result<&PinRef, WireId>)> {
    let pins = n.pins.iter().map(|(s, r)| (*s, Ok(r)));
    pins.chain(n.wires.iter().map(|(s, w)| (*s, Err(*w))))
}
/// The first net of `to` whose members come from several nets of `from`.
pub fn mixed(from: &[cc_net::Net], to: &[cc_net::Net]) -> Option<(usize, BTreeSet<usize>)> {
    let all = from.iter().enumerate();
    let net_of: HashMap<_, usize> = all
        .flat_map(|(i, n)| members(n).map(move |m| (m, i)))
        .collect();
    to.iter().enumerate().find_map(|(i, n)| {
        let nets: BTreeSet<usize> = members(n).filter_map(|m| net_of.get(&m)).copied().collect();
        (nets.len() > 1).then_some((i, nets))
    })
}
/// Are the same pins, wires and ports connected? New wires do not count.
pub fn same_nets(old: &Project, new: &Project) -> Res<()> {
    let ((was, lost_a), (is, lost_b)) = (cc_net::extract(old), cc_net::extract(new));
    if let Some((_, nets)) = mixed(&was, &is) {
        let names: Vec<&str> = nets.iter().map(|i| was[*i].name.0.as_str()).collect();
        return Err(err(
            "blocked",
            format!(
                "This would join the nets {}; choose another place, or connect them with schematic.connect first",
                names.join(" and ")
            ),
        ));
    }
    if let Some((i, _)) = mixed(&is, &was) {
        return Err(err(
            "blocked",
            format!(
                "This would cut the net {}; choose another place",
                was[i].name.0
            ),
        ));
    }
    let loose = |f: Vec<Finding>| -> Vec<Vec<Item>> {
        let f = f.into_iter().filter(|f| f.code == "unconnected-port");
        f.map(|f| f.subjects).collect()
    };
    if loose(lost_a) != loose(lost_b) {
        return Err(err(
            "blocked",
            "This would connect or cut a sheet port; choose another place",
        ));
    }
    Ok(())
}

/// The box around an item: pads, pins and graphics. A text counts with its anchor only.
pub fn bounds(p: &Project, item: &Item) -> Option<(Pt, Pt)> {
    // Each point with the distance the copper or circle reaches around it.
    let mut out: Vec<(Pt, i64)> = Vec::new();
    let drawn = |kind: &DrawingKind| -> Vec<(Pt, i64)> {
        if let DrawingKind::Seg(s) = kind {
            return flatten(s).into_iter().map(|q| (q, 0)).collect();
        }
        let r = match kind {
            DrawingKind::Circle { r, .. } => r.0,
            _ => 0,
        };
        let mut kind = kind.clone();
        points(&mut kind).into_iter().map(|q| (*q, r)).collect()
    };
    let solid = |d: &&Drawing| !matches!(d.kind, DrawingKind::Text { .. });
    let b = p.board.as_ref();
    match item {
        Item::Symbol(k, id) => {
            let y = p.sheets.get(k)?.symbols.get(id)?;
            let part = p.shown_part(y);
            if let Some(x) = part {
                out.extend(x.pins.iter().map(|x| (x.at, 0)));
                out.extend(x.drawings.iter().filter(solid).flat_map(|d| drawn(&d.kind)));
            }
            for q in &mut out {
                q.0 = cc_geom::place(q.0, y.at, y.rot, y.mirror);
            }
            if out.is_empty() {
                out.push((y.at, 0));
            }
        }
        Item::Wire(k, id) => {
            let w = p.sheets.get(k)?.wires.get(id)?;
            out.extend(w.path.iter().map(|q| (*q, 0)));
        }
        Item::Shape(k, id) => out = drawn(&p.sheets.get(k)?.shapes.get(id)?.kind),
        Item::Sheet(k, id) => {
            let c = p.sheets.get(k)?.children.iter().find(|c| c.sheet == *id)?;
            out.extend([(c.at, 0), (c.at + c.size, 0)]);
        }
        Item::Footprint(id) => {
            let f = b?.footprints.get(id)?;
            for x in &f.footprint.pads {
                let (w, h) = (x.size.x.0 / 2, x.size.y.0 / 2);
                let round = matches!(x.shape, PadShape::Round) && w == h;
                let corners = match &x.shape {
                    PadShape::Polygon(v) if !v.is_empty() => v.clone(),
                    _ if round => vec![Pt::default()],
                    _ => [(-w, -h), (w, -h), (w, h), (-w, h)]
                        .map(|(x, y)| Pt::new(x, y))
                        .to_vec(),
                };
                let r = if round { w } else { 0 };
                out.extend(
                    corners
                        .into_iter()
                        .map(|q| (cc_geom::place(q, x.at, x.rot, false), r)),
                );
            }
            let graphics = f.footprint.drawings.iter().filter(solid);
            out.extend(graphics.flat_map(|d| drawn(&d.kind)));
            for q in &mut out {
                q.0 = cc_geom::place(q.0, f.at, f.rot, f.back);
            }
            if out.is_empty() {
                out.push((f.at, 0));
            }
        }
        Item::Track(id) => {
            let t = b?.tracks.get(id)?;
            let path = flatten(&t.seg).into_iter();
            out.extend(path.map(|q| (q, t.width.0 / 2)));
        }
        Item::Via(id) => {
            let v = b?.vias.get(id)?;
            out.push((v.at, v.size.0 / 2));
        }
        Item::Zone(id) => out.extend(b?.zones.get(id)?.outline.iter().map(|q| (*q, 0))),
        Item::BoardShape(id) => out = drawn(&b?.drawings.get(id)?.kind),
        Item::Net(_) | Item::Pad(..) => return None,
    }
    out.into_iter()
        .map(|(q, r)| (q - Pt::new(r, r), q + Pt::new(r, r)))
        .reduce(around)
}
/// The box around two boxes.
pub fn around(a: (Pt, Pt), b: (Pt, Pt)) -> (Pt, Pt) {
    let lo = Pt {
        x: a.0.x.min(b.0.x),
        y: a.0.y.min(b.0.y),
    };
    let hi = Pt {
        x: a.1.x.max(b.1.x),
        y: a.1.y.max(b.1.y),
    };
    (lo, hi)
}
