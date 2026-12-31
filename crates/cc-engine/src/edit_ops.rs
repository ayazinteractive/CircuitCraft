//! Commands on selections: move, copy, paste, align, annotate, text and shapes on sheets.
mod clip;
pub(crate) mod shift;
mod tidy;
use crate::run::{Res, bad, board_mut, err, field_key, missing, params, parse, sheet_mut};
use crate::table::schema;
use crate::{Access, CommandError, CommandSpec, Effect};
use cc_model::*;
use serde_json::{Value, json};
use shift::Selection;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

macro_rules! spec {
    ($id:literal, $label:literal, $icon:literal, $key:expr, $effect:ident, $($input:tt)*) => {
        CommandSpec {
            id: $id,
            label: $label,
            icon: $icon,
            shortcut: $key,
            effect: Effect::$effect,
            input: concat!($($input)*),
        }
    };
}
#[rustfmt::skip]
pub const COMMANDS: &[CommandSpec] = &[
    spec!("edit.move", "Move selection", "select", None, Edit,
        r#"{"type":"object","description":"Wires to the rest of the sheet stay attached","properties":{"items":"#, schema!(items), r#","by":"#, schema!(pt), r#"},"required":["items","by"],"additionalProperties":false}"#),
    spec!("edit.copy", "Copy", "sheet", Some("Cmd+C"), Read,
        r#"{"type":"object","properties":{"items":"#, schema!(items), r#"},"required":["items"],"additionalProperties":false}"#),
    spec!("edit.paste", "Paste", "sheet", Some("Cmd+V"), Edit,
        r#"{"type":"object","properties":{"clip":{"type":"object","description":"The clip from edit.copy, also from another project"},"at":"#, schema!(pt), r#","sheet":{"type":"string"}},"required":["clip","at"],"additionalProperties":false}"#),
    spec!("edit.duplicate", "Duplicate", "sheet", Some("Cmd+D"), Edit,
        r#"{"type":"object","properties":{"items":"#, schema!(items), r#","by":"#, schema!(pt), r#"},"required":["items","by"],"additionalProperties":false}"#),
    spec!("edit.align", "Align or distribute", "rule", None, Edit,
        r#"{"type":"object","properties":{"items":"#, schema!(items), r#","how":{"enum":["left","right","top","bottom","center_x","center_y","distribute_x","distribute_y"]}},"required":["items","how"],"additionalProperties":false}"#),
    spec!("edit.tidy", "Tidy up", "align_left", None, Edit,
        r#"{"type":"object","description":"Lines up parts of a sheet that nearly are, evens the gaps of a row and draws their wires straight and around bodies. The nets stay","properties":{"items":"#, schema!(items), r#"},"required":["items"],"additionalProperties":false}"#),
    spec!("edit.lock", "Lock or unlock", "pin", None, Edit,
        r#"{"type":"object","description":"Footprints, tracks and vias","properties":{"items":"#, schema!(items), r#","locked":{"type":"boolean"}},"required":["items","locked"],"additionalProperties":false}"#),
    spec!("schematic.annotate", "Annotate designators", "label", None, Edit,
        r#"{"type":"object","description":"missing fills open and duplicate designators, all renumbers by position","properties":{"scope":{"enum":["missing","all"]},"order":{"enum":["down","across"]}},"required":["scope"],"additionalProperties":false}"#),
    spec!("schematic.set_fields", "Set fields of symbols", "label", None, Edit,
        r#"{"type":"object","properties":{"ids":{"type":"array","items":{"type":"string"},"minItems":1},"fields":{"type":"object","description":"An empty value removes the field","additionalProperties":{"type":"string"},"minProperties":1}},"required":["ids","fields"],"additionalProperties":false}"#),
    spec!("schematic.replace", "Find and replace text", "search", None, Edit,
        r#"{"type":"object","properties":{"find":{"type":"string","minLength":1},"with":{"type":"string"},"key":{"type":"string","description":"Only this field; net_name for net names"}},"required":["find","with"],"additionalProperties":false}"#),
    spec!("schematic.shape", "Draw text or shape on sheet", "rectangle", None, Edit,
        r#"{"type":"object","properties":{"id":{"type":"string"},"sheet":{"type":"string"},"kind":"#, schema!(kind), r#","width":{"type":"integer","minimum":0}},"required":["kind"],"additionalProperties":false}"#),
    spec!("schematic.set_paper", "Set paper size", "sheet", None, Edit,
        r#"{"type":"object","properties":{"sheet":{"type":"string"},"paper":{"enum":["","A4","A3","A2","A1","A0","letter","ansi_b"]}},"required":["sheet","paper"],"additionalProperties":false}"#),
    spec!("project.set_info", "Edit title block", "settings", None, Edit,
        r#"{"type":"object","properties":{"fields":{"type":"object","description":"Company, revision, author, date and others; an empty value removes the field","additionalProperties":{"type":"string"},"minProperties":1}},"required":["fields"],"additionalProperties":false}"#),
];
const PAPERS: [&str; 8] = ["", "A4", "A3", "A2", "A1", "A0", "letter", "ansi_b"];

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Left,
    Right,
    Top,
    Bottom,
    CenterX,
    CenterY,
    DistributeX,
    DistributeY,
}
#[derive(PartialEq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Which {
    Missing,
    All,
}
#[derive(Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    Down,
    Across,
}
type Fields = BTreeMap<String, String>;
params! {
    Move { items: Vec<Item>, by: Pt }
    Items { items: Vec<Item> }
    Paste { clip: Value, at: Pt, sheet: Option<SheetId> }
    Align { items: Vec<Item>, how: How }
    Lock { items: Vec<Item>, locked: bool }
    Annotate { scope: Which, #[serde(default)] order: Order }
    SetFields { ids: Vec<SymbolId>, fields: Fields }
    Replace { find: String, with: String, key: Option<String> }
    Shape { id: Option<ShapeId>, sheet: Option<SheetId>, kind: DrawingKind, width: Option<Nm> }
    Paper { sheet: SheetId, paper: String }
    Info { fields: Fields }
}
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, _access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "edit.move" => parse::<Move>(v).and_then(|q| {
            shift::check_locked(next, &q.items)?;
            shift::shift(next, &[(q.items, q.by)])
        }),
        "edit.copy" => parse::<Items>(v).and_then(|q| clip::copy(next, &q.items)),
        "edit.paste" => parse::<Paste>(v)
            .and_then(|q| clip::paste(next, clip::read(q.clip)?, clip::Spot::At(q.at), q.sheet)),
        "edit.duplicate" => parse::<Move>(v).and_then(|q| clip::duplicate(next, &q.items, q.by)),
        "edit.align" => parse(v).and_then(|q| align(next, q)),
        "edit.tidy" => parse(v).and_then(|q| tidy::tidy(next, q)),
        "edit.lock" => parse(v).and_then(|q| lock(next, q)),
        "schematic.annotate" => parse(v).and_then(|q| annotate(next, q)),
        "schematic.set_fields" => parse::<SetFields>(v).and_then(|mut q| {
            q.fields = known_keys(q.fields);
            set_fields(next, q)
        }),
        "schematic.replace" => parse(v).and_then(|q| replace(next, q)),
        "schematic.shape" => parse(v).and_then(|q| shape(next, q)),
        "schematic.set_paper" => parse::<Paper>(v).and_then(|q| {
            if !PAPERS.contains(&q.paper.as_str()) {
                return Err(bad("paper", format!("Use one of {PAPERS:?}")));
            }
            sheet_mut(Arc::make_mut(next), Some(q.sheet))?.1.paper = q.paper;
            let moved = shift::onto_paper(Arc::make_mut(next), q.sheet)?;
            Ok(json!({ "moved": moved }))
        }),
        "project.set_info" => parse::<Info>(v).and_then(|q| {
            check_keys(&q.fields)?;
            merge(&mut Arc::make_mut(next).info, &q.fields);
            Ok(json!({}))
        }),
        _ => return None,
    })
}

pub(crate) fn known_keys<T>(fields: BTreeMap<String, T>) -> BTreeMap<String, T> {
    let fields = fields.into_iter();
    fields.map(|(k, v)| (field_key(k), v)).collect()
}
fn check_keys(fields: &Fields) -> Res<()> {
    if fields.is_empty() || fields.keys().any(|k| k.trim().is_empty()) {
        return Err(bad("fields", "Give at least one field, each with a name"));
    }
    Ok(())
}
/// Sets every field; an empty value removes it.
fn merge(into: &mut Fields, fields: &Fields) {
    for (k, v) in fields {
        if v.is_empty() {
            into.remove(k);
        } else {
            into.insert(k.clone(), v.clone());
        }
    }
}
fn set_fields(next: &mut Arc<Project>, q: SetFields) -> Res<Value> {
    check_keys(&q.fields)?;
    let ids: BTreeSet<SymbolId> = q.ids.into_iter().collect();
    if ids.is_empty() {
        return Err(bad("ids", "Give at least one symbol"));
    }
    let p = Arc::make_mut(next);
    let mut fields = q.fields;
    let designator = fields.remove("designator");
    for id in &ids {
        crate::run::sheet_of(p, *id)?;
        if let Some(d) = &designator {
            // With several components the second one finds the name taken.
            crate::run::rename_component(p, *id, d, "fields")?;
        }
    }
    let ids: Vec<_> = crate::run::whole(p, ids).into_iter().collect();
    crate::run::each(p, &ids, |s| merge(&mut s.fields, &fields));
    let keys: Vec<&str> = fields.keys().map(String::as_str).collect();
    let other = crate::channels::own::hidden(p, &ids, &keys);
    if other.is_empty() {
        return Ok(json!({}));
    }
    Ok(json!({"different_in_channel": other}))
}
fn replace(next: &mut Arc<Project>, q: Replace) -> Res<Value> {
    if q.find.is_empty() {
        return Err(bad("find", "The text to find must not be empty"));
    }
    let old = next.clone();
    let p = Arc::make_mut(next);
    let mut count = 0;
    let mut swap = |text: &mut String| {
        if text.contains(&q.find) {
            *text = text.replace(&q.find, &q.with);
            count += 1;
            return true;
        }
        false
    };
    let wanted = |key: &str| q.key.as_deref().is_none_or(|k| k == key);
    let mut names = Vec::new();
    let leads = p.leads();
    for s in p.sheets.values_mut() {
        for (id, y) in &mut s.symbols {
            for (_, v) in y.fields.iter_mut().filter(|x| wanted(x.0)) {
                // The units of a component have the same fields; they count once.
                if leads.get(id) == Some(id) {
                    swap(v);
                } else {
                    *v = v.replace(&q.find, &q.with);
                }
            }
        }
        if wanted("net_name") {
            // A port and the label inside its sheet are one name.
            let ports = s.children.iter_mut().flat_map(|c| &mut c.ports);
            let labels = s.wires.values_mut().filter_map(|w| w.net_name.as_mut());
            for name in labels.chain(ports.map(|x| &mut x.0)) {
                if swap(name) {
                    names.push(name.clone());
                }
            }
        }
    }
    for f in p.channels.values_mut() {
        for (_, v) in f.iter_mut().filter(|x| wanted(x.0) && !x.1.is_empty()) {
            swap(v);
        }
    }
    for n in &names {
        crate::sheets::no_slash("with", n)?;
        crate::rules::free_name("with", n, std::iter::empty())?;
    }
    if !names.is_empty() {
        for c in p.sheets.values().flat_map(|s| &s.children) {
            let mut seen = HashSet::new();
            if let Some(x) = c.ports.iter().find(|x| !seen.insert(&x.0)) {
                return Err(bad("with", format!("Two ports would be named {}", x.0)));
            }
        }
        shift::same_nets(&old, p)?;
    }
    Ok(json!({"count": count}))
}
/// Refuses drawings that cannot be seen or measured.
pub(crate) fn check_drawing(kind: &DrawingKind, width: Nm) -> Res<()> {
    let no = |m| Err(bad("kind", m));
    match kind {
        _ if width.0 < 0 => Err(bad("width", "Width must not be negative")),
        DrawingKind::Seg(Seg::Line { a, b }) if a == b => no("The line has no length"),
        DrawingKind::Seg(Seg::Arc { a, mid, b }) if a == mid || mid == b || a == b => {
            no("An arc needs three different points")
        }
        DrawingKind::Circle { r, .. } if r.0 <= 0 => no("The radius must be greater than zero"),
        DrawingKind::Poly(q) if q.outer.len() < 3 || q.holes.iter().any(|h| h.len() < 3) => {
            no("A polygon needs at least three points")
        }
        DrawingKind::Text { text, height, .. } if text.trim().is_empty() || height.0 <= 0 => {
            no("Text needs at least one character and a height greater than zero")
        }
        _ => Ok(()),
    }
}
fn shape(next: &mut Arc<Project>, q: Shape) -> Res<Value> {
    let p = Arc::make_mut(next);
    let sheet = match (q.id, q.sheet) {
        (Some(id), None) => {
            let mut all = p.sheets.iter();
            let on = all.find(|(_, s)| s.shapes.contains_key(&id));
            Some(*on.ok_or_else(|| missing("shape"))?.0)
        }
        (_, sheet) => sheet,
    };
    let s = sheet_mut(p, sheet)?.1;
    let old =
        q.id.map(|id| s.shapes.get(&id).ok_or_else(|| missing("shape")))
            .transpose()?;
    let width = q.width.or(old.map(|d| d.width)).unwrap_or(Nm(150_000));
    check_drawing(&q.kind, width)?;
    // The default id is 0, not a new one.
    #[allow(clippy::unwrap_or_default)]
    let id = q.id.unwrap_or_else(ShapeId::new);
    let layer = LayerId(0);
    let kind = q.kind;
    s.shapes.insert(id, Drawing { layer, width, kind });
    Ok(json!({"id": id}))
}
fn lock(next: &mut Arc<Project>, q: Lock) -> Res<Value> {
    Selection::new(next, &q.items)?;
    let b = board_mut(next).map_err(|_| bad("items", "Only board items can be locked"))?;
    for item in &q.items {
        let flag = match item {
            Item::Footprint(id) => b.footprints.get_mut(id).map(|x| &mut x.locked),
            Item::Track(id) => b.tracks.get_mut(id).map(|x| &mut x.locked),
            Item::Via(id) => b.vias.get_mut(id).map(|x| &mut x.locked),
            _ => {
                return Err(bad(
                    "items",
                    "Only footprints, tracks and vias can be locked",
                ));
            }
        };
        *flag.ok_or_else(|| missing("board item"))? = q.locked;
    }
    Ok(json!({}))
}
/// Wires and tracks in the selection are left alone: wires follow their symbols.
fn align(next: &mut Arc<Project>, q: Align) -> Res<Value> {
    let sel = Selection::new(next, &q.items)?;
    if sel.spaces() > 1 {
        return Err(bad("items", "Align items of one sheet or of the board"));
    }
    let mut seen = BTreeSet::new();
    let mut boxes: Vec<(Item, (Pt, Pt))> = q
        .items
        .into_iter()
        .filter(|i| !matches!(i, Item::Wire(..) | Item::Track(_)) && seen.insert(i.clone()))
        .filter_map(|i| shift::bounds(next, &i).map(|b| (i, b)))
        .collect();
    let spread = matches!(q.how, How::DistributeX | How::DistributeY);
    if boxes.len() < if spread { 3 } else { 2 } {
        return Err(bad(
            "items",
            "Select at least two items to align and three to distribute; wires and tracks do not count",
        ));
    }
    let items: Vec<Item> = boxes.iter().map(|b| b.0.clone()).collect();
    shift::check_locked(next, &items)?;
    let flat = matches!(
        q.how,
        How::Left | How::Right | How::CenterX | How::DistributeX
    );
    // One axis only: (low, high) of each box.
    let span = |b: &(Pt, Pt)| {
        if flat {
            (b.0.x.0, b.1.x.0)
        } else {
            (b.0.y.0, b.1.y.0)
        }
    };
    boxes.sort_by_key(|(_, b)| span(b));
    let spans: Vec<(i64, i64)> = boxes.iter().map(|(_, b)| span(b)).collect();
    let lo = spans.iter().map(|s| s.0).min().unwrap_or_default();
    let hi = spans.iter().map(|s| s.1).max().unwrap_or_default();
    let filled: i64 = spans.iter().map(|s| s.1 - s.0).sum();
    let gaps = spans.len() as i64 - 1;
    let mut before = 0;
    let mut steps = Vec::new();
    for (i, ((item, _), (a, b))) in boxes.into_iter().zip(spans).enumerate() {
        let mut by = match q.how {
            How::Left | How::Top => lo - a,
            How::Right | How::Bottom => hi - b,
            How::CenterX | How::CenterY => (lo + hi - a - b) / 2,
            // The same gap between neighbours; the outer two stay where they are.
            How::DistributeX | How::DistributeY => {
                lo + before + (hi - lo - filled) * i as i64 / gaps - a
            }
        };
        before += b - a;
        let origin = match &item {
            Item::Symbol(s, id) => next.sheets[s].symbols.get(id).map(|x| x.at),
            Item::Sheet(s, id) => {
                let mut all = next.sheets[s].children.iter();
                all.find(|c| c.sheet == *id).map(|c| c.at)
            }
            _ => None,
        };
        if let Some(at) = origin {
            let v = if flat { at.x.0 } else { at.y.0 };
            by = shift::snap(v + by) - v;
        }
        steps.push((
            vec![item],
            if flat { Pt::new(by, 0) } else { Pt::new(0, by) },
        ));
    }
    let first = shift::shift(next, &steps);
    if first.is_ok() {
        return first;
    }
    // One symbol may have passed over another on the way: the other order can avoid that.
    steps.reverse();
    shift::shift(next, &steps).or(first)
}

/// Designators in use and the next number to try for each prefix.
#[derive(Default)]
struct Names {
    used: HashSet<String>,
    next: HashMap<String, u32>,
}
impl Names {
    fn free(&mut self, prefix: &str) -> String {
        let n = self.next.entry(prefix.into()).or_default();
        loop {
            *n += 1;
            let name = format!("{prefix}{n}");
            if self.used.insert(name.clone()) {
                return name;
            }
        }
    }
}
/// "R12" and "R?" give "R"; a designator without letters gives the part's prefix.
fn stem<'a>(designator: &'a str, part: Option<&'a Part>) -> &'a str {
    let d = designator.trim().trim_end_matches('?');
    // The number of R1_CH2 is 1: counting on behind the channel would give the name R1 has in another one.
    let number = |x: &(usize, &str)| {
        let d = &d[..x.0];
        d.ends_with(|c: char| c.is_ascii_digit()) && !d.starts_with(|c: char| c.is_ascii_digit())
    };
    let channel = d.match_indices('_').find(number);
    let d = channel.map_or(d, |x| &d[..x.0]);
    let d = d.trim_end_matches(|c: char| c.is_ascii_digit());
    let own = part.map_or("", |x| x.prefix.as_str());
    [d, own, "U"]
        .into_iter()
        .find(|x| !x.is_empty())
        .unwrap_or_default()
}
/// Still to be numbered: nothing, "R?" or just the part's prefix.
fn open(designator: &str, part: Option<&Part>) -> bool {
    let d = designator.trim();
    d.is_empty() || d.ends_with('?') || part.is_some_and(|x| x.prefix == d)
}
fn annotate(next: &mut Arc<Project>, q: Annotate) -> Res<Value> {
    let p = Arc::make_mut(next);
    let mut rank: HashMap<SheetId, usize> = HashMap::new();
    let mut todo: Vec<SheetId> = p.sheets.keys().rev().copied().chain([p.root]).collect();
    while let Some(id) = todo.pop() {
        let n = rank.len();
        if let Some(s) = p.sheets.get(&id)
            && let std::collections::hash_map::Entry::Vacant(e) = rank.entry(id)
        {
            e.insert(n);
            todo.extend(s.children.iter().rev().map(|c| c.sheet));
        }
    }
    let mut all: Vec<(SymbolId, SheetId, &Symbol)> = p
        .sheets
        .iter()
        .flat_map(|(k, s)| s.symbols.iter().map(|(id, y)| (*id, *k, y)))
        .collect();
    // Ids rise with age, so of two equal designators the older symbol keeps it.
    all.sort_by_key(|x| x.0);
    // Units under one name are numbered together; a second copy of a unit needs a name of its own.
    let mut groups: Vec<Vec<(SymbolId, SheetId, &Symbol)>> = Vec::new();
    let mut group_of: HashMap<(PartId, &str), usize> = HashMap::new();
    for x in all {
        let known = x.2.group().and_then(|g| group_of.get(&g));
        match known.and_then(|i| groups.get_mut(*i)) {
            Some(g) if g.iter().all(|y| y.2.unit != x.2.unit) => g.push(x),
            _ => {
                if let Some(g) = x.2.group() {
                    group_of.entry(g).or_insert(groups.len());
                }
                groups.push(vec![x]);
            }
        }
    }
    let mut names = Names::default();
    let mut fill = Vec::new();
    // Components that may still have free units: one of their symbols, their name and the units they have.
    let mut room: Vec<(&Symbol, String, Vec<u8>)> = Vec::new();
    for g in &groups {
        let y = g[0].2;
        let part = p.parts.get(&y.part);
        // A name without a number, such as "J_USB", was given by hand.
        let numbered = y.designator.ends_with(|c: char| c.is_ascii_digit());
        let fresh = open(&y.designator, part);
        let again = q.scope == Which::All && numbered;
        if fresh || again || !names.used.insert(y.designator.clone()) {
            let place = |(id, sheet, y): &(SymbolId, SheetId, &Symbol)| {
                let at = if q.order == Order::Down {
                    (y.at.x, y.at.y)
                } else {
                    (y.at.y, y.at.x)
                };
                (rank.get(sheet).copied(), at, *id)
            };
            let first = g.iter().map(place).min();
            // Only a unit that has no component yet may join another one.
            fill.push((first, fresh || !again, stem(&y.designator, part), g));
        } else if y.unit > 0 {
            let units = g.iter().map(|x| x.2.unit).collect();
            room.push((y, y.designator.clone(), units));
        }
    }
    fill.sort_by_key(|x| x.0);
    let mut plan: Vec<(SymbolId, SheetId, String)> = Vec::new();
    let mut changes = Vec::new();
    for (_, loose, prefix, g) in fill {
        let y = g[0].2;
        let like = |x: &Symbol| {
            (x.part, &x.fields, &x.spice_override) == (y.part, &y.fields, &y.spice_override)
        };
        let units: Vec<u8> = g.iter().map(|x| x.2.unit).collect();
        let fits = |r: &&mut (&Symbol, String, Vec<u8>)| {
            loose && like(r.0) && r.2.iter().all(|u| !units.contains(u))
        };
        let name = match room.iter_mut().find(fits) {
            Some(r) if y.unit > 0 => {
                r.2.extend(&units);
                r.1.clone()
            }
            _ => {
                let name = names.free(prefix);
                if y.unit > 0 {
                    room.push((y, name.clone(), units));
                }
                name
            }
        };
        if y.designator != name {
            changes.push([y.designator.clone(), name.clone()]);
        }
        plan.extend(g.iter().map(|x| (x.0, x.1, name.clone())));
    }
    for (id, sheet, new) in plan {
        if let Some(y) = sheet_mut(p, Some(sheet))?.1.symbols.get_mut(&id) {
            y.designator = new;
        }
    }
    Ok(json!({"changes": changes}))
}
