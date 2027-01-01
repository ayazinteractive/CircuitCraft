//! Library commands: search, copy a part into the project, change footprints and SPICE models.
use crate::run::{MAX_POINT, Res, bad, err, failed, missing, params, parse};
use crate::{Access, CommandError, CommandSpec, Effect};
use cc_library::Index;
use cc_model::*;
use cc_spice::models;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

params! {
    Query { query: String, limit: Option<usize>, installed: Option<bool> }
    Footprints { part: String, query: Option<String>, limit: Option<usize> }
    Add { part: String, footprint: Option<String> }
    SetFootprint { ids: Vec<SymbolId>, footprint: String }
    ModelFile { path: PathBuf }
    SetModel { id: SymbolId, path: Option<PathBuf>, name: Option<String>, card: Option<String>, nodes: Option<Vec<String>> }
}
macro_rules! command {
    ($id:literal, $label:literal, $icon:literal, $effect:ident, $input:literal) => {
        CommandSpec {
            id: $id,
            label: $label,
            icon: $icon,
            shortcut: None,
            effect: Effect::$effect,
            input: $input,
        }
    };
}
pub const COMMANDS: &[CommandSpec] = &[
    command!(
        "library.search",
        "Search library",
        "search",
        Read,
        r#"{"type":"object","description":"Every word must match. installed_error says why the installed libraries could not be read","properties":{"query":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":1000,"description":"Default 50"},"installed":{"type":"boolean","description":"true: only installed libraries; false: only project parts and the several hundred common ones that come with the program"}},"required":["query"],"additionalProperties":false}"#
    ),
    command!(
        "library.footprints",
        "List footprints for a part",
        "footprint",
        Read,
        r#"{"type":"object","description":"Without a query: footprints that fit the part. With a query: the whole library, the fitting ones first","properties":{"part":{"type":"string","description":"Library:Symbol, or the id or name of a project part"},"query":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":1000,"description":"Default 50"}},"required":["part"],"additionalProperties":false}"#
    ),
    command!(
        "library.add",
        "Add library part to project",
        "library",
        Edit,
        r#"{"type":"object","properties":{"part":{"type":"string","description":"Library:Symbol from library.search"},"footprint":{"type":"string","description":"Library:Footprint; default: the one the symbol names"}},"required":["part"],"additionalProperties":false}"#
    ),
    command!(
        "schematic.set_footprint",
        "Set footprint",
        "footprint",
        Edit,
        r#"{"type":"object","description":"Run board.update_from_schematic afterwards","properties":{"ids":{"type":"array","minItems":1,"items":{"type":"string"}},"footprint":{"type":"string","description":"Library:Footprint, or empty for none"}},"required":["ids","footprint"],"additionalProperties":false}"#
    ),
    command!(
        "library.spice_models",
        "List SPICE models in a file",
        "simulate",
        Read,
        r#"{"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}"#
    ),
    command!(
        "schematic.set_model",
        "Set SPICE model",
        "simulate",
        Edit,
        r#"{"type":"object","description":"Attaches a .model or .subckt from a file or from the given text to the symbol's part","properties":{"id":{"type":"string"},"path":{"type":"string"},"name":{"type":"string","description":"Needed if there is more than one model"},"card":{"type":"string","description":"Model text instead of a file; empty removes the model"},"nodes":{"type":"array","items":{"type":"string"},"description":"Symbol pin (number or name) for each model pin in order, 0 for ground; left out: matched by name"}},"required":["id"],"additionalProperties":false}"#
    ),
];
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "library.search" => search(v, next, access),
        "library.footprints" => parse(v).and_then(|q| footprints(next, q, access)),
        "library.add" => parse::<Add>(v)
            .and_then(|q| add(next, &q.part, q.footprint.as_deref(), access))
            .map(|id| json!({"id": id})),
        "schematic.set_footprint" => parse(v).and_then(|q| set_footprint(next, q, access)),
        "library.spice_models" => parse(v).and_then(|q| spice_models(q, access)),
        "schematic.set_model" => parse(v).and_then(|q| set_model(next, q, access)),
        "schematic.place" => {
            let part = v.get("part")?.as_str()?;
            if find(next, part).is_some() {
                return None;
            }
            // The plain name of a part that comes with the program will do, except for the simple ones.
            let simple = |n: &str| samples::parts().iter().any(|x| x.name == n);
            let ours = cc_library::own_id(part).filter(|_| !simple(part));
            let part = ours.as_deref().unwrap_or(part);
            if !part.contains(':') {
                return None;
            }
            // A further unit is of its component's part, which may have got a footprint of its own.
            let own = v["designator"].as_str().and_then(|d| {
                let id = next.symbols().find(|x| x.1.designator == d)?.1.part;
                (next.parts.get(&id)?.fields.get("library")? == part).then_some(id)
            });
            // Through the project, so the second resistor uses the part of the first.
            let id = own.map_or_else(|| add(next, part, None, access), Ok);
            id.and_then(|id| {
                let mut v = v.clone();
                v["part"] = json!(id);
                crate::run::run("schematic.place", &v, next, 0, access)
            })
        }
        _ => return None,
    })
}

/// The index that knows these ids: nobody has to wait for the installed libraries to use a part of ours.
fn index_of(ids: &[Option<&str>], cancel: &Cancel) -> Res<Arc<Index>> {
    match ids.iter().flatten().all(|id| cc_library::is_own(id)) {
        true => Ok(cc_library::own_parts()),
        false => index(cancel),
    }
}
/// The installed libraries; the first call reads them.
fn index(cancel: &Cancel) -> Res<Arc<Index>> {
    cc_library::open_default(cancel).map_err(|e| err("library", e))
}
fn limit(n: Option<usize>) -> Res<usize> {
    match n.unwrap_or(50) {
        n @ 1..=1000 => Ok(n),
        _ => Err(bad("limit", "Limit must be between 1 and 1000")),
    }
}
fn search(v: &Value, next: &Project, access: &Access) -> Res<Value> {
    let q = parse::<Query>(v)?;
    let limit = limit(q.limit)?;
    let query = q.query.to_lowercase();
    let mut found: BTreeMap<String, Value> = BTreeMap::new();
    if q.installed != Some(true) {
        let library = samples::parts()
            .into_iter()
            .filter(|x| cc_library::own_id(&x.name).is_none())
            .map(|x| (x.name.clone(), x, "built-in"));
        let own = next
            .parts
            .iter()
            .map(|(id, x)| (String::from(*id), x.clone(), "project"));
        for (id, x, source) in library.chain(own) {
            let about = x.fields.get("description").map_or("", String::as_str);
            let text = format!("{}\n{about}", x.name).to_lowercase();
            if query.split_whitespace().all(|w| text.contains(w)) {
                let footprint = x.footprint.as_ref().map_or("", |f| &f.name);
                let row = json!({"id": id, "name": x.name, "description": about,
                    "pins": x.pins.len(), "units": x.unit_count(), "footprint": footprint,
                    "source": source});
                found.insert(x.name, row);
            }
        }
    }
    let mut parts: Vec<Value> = found.into_values().take(limit).collect();
    let mut out = json!({});
    let row = |e: &cc_library::Entry, source: &str| {
        json!({"id": e.id, "name": e.id.split_once(':').map_or("", |x| x.1),
            "description": e.description, "pins": e.pins, "footprint": e.footprint,
            "source": source})
    };
    if q.installed != Some(true) {
        let own = cc_library::own_parts();
        let hits = own.search(&q.query, limit - parts.len());
        parts.extend(hits.into_iter().map(|e| row(e, "built-in")));
    }
    if q.installed != Some(false) {
        match index(&access.cancel) {
            Err(e) => out["installed_error"] = json!(e.message),
            Ok(index) => {
                let room = limit - parts.len();
                let others = |query: &str, n: usize| {
                    let hits = index.search(query, usize::MAX).into_iter();
                    hits.filter(|e| !cc_library::is_own(&e.id))
                        .take(n)
                        .collect::<Vec<_>>()
                };
                let mut hits = others(&q.query, room);
                // Every word has to match, which a description in one's own words rarely does.
                let mut words: Vec<&str> = q.query.split_whitespace().collect();
                while hits.is_empty() && parts.is_empty() && words.len() > 1 {
                    words.pop();
                    let fewer = words.join(" ");
                    hits = others(&fewer, limit);
                    if !hits.is_empty() {
                        out["hint"] =
                            json!(format!("Nothing has every word; these match \"{fewer}\""));
                    }
                }
                parts.extend(hits.into_iter().map(|e| row(e, "installed")));
            }
        }
    }
    out["parts"] = json!(parts);
    Ok(out)
}
/// A project part by id or name.
fn find(p: &Project, key: &str) -> Option<PartId> {
    let hit = |(id, x): &(&PartId, &Part)| x.name == key || String::from(**id) == key;
    p.parts.iter().find(hit).map(|x| *x.0)
}
fn footprints(p: &Project, q: Footprints, access: &Access) -> Res<Value> {
    let limit = limit(q.limit)?;
    let own = find(p, &q.part).and_then(|id| p.parts.get(&id));
    let id = own.and_then(|x| x.fields.get("library"));
    let id = id.unwrap_or(&q.part);
    let index = match q.query {
        None => index_of(&[Some(id)], &access.cancel)?,
        Some(_) => index(&access.cancel)?,
    };
    if own.is_none() && index.entry(id).is_none() {
        return Err(CommandError {
            field: Some("part".into()),
            ..missing(&q.part)
        });
    }
    let mut list = index.footprints_for(id);
    if let Some(query) = q.query.as_ref().filter(|q| !q.trim().is_empty()) {
        let hits = index.search_footprints(query, usize::MAX);
        let set: HashSet<&str> = hits.iter().copied().collect();
        list.retain(|f| set.contains(f));
        let first: HashSet<&str> = list.iter().copied().collect();
        list.extend(hits.into_iter().filter(|f| !first.contains(f)));
    }
    if let Some(query) = &q.query {
        // "0603" is the size R_0603_1608Metric, not the metric name in R_0201_0603Metric.
        let size = format!("_{}_", query.trim());
        list.sort_by_key(|f| !f.contains(&size));
    }
    list.truncate(limit);
    Ok(json!({"footprints": list}))
}
/// A part of an installed library, for `schematic.place` with "Library:Symbol".
pub fn installed(id: &str) -> Option<Res<Part>> {
    id.contains(':').then(|| load(id, None, &Cancel::default()))
}
fn load(id: &str, footprint: Option<&str>, cancel: &Cancel) -> Res<Part> {
    let index = index_of(&[Some(id), footprint], cancel)?;
    if index.entry(id).is_none() {
        let hint = if index.entries.is_empty() {
            "no installed KiCad libraries were found"
        } else {
            "look it up with library.search"
        };
        return Err(CommandError {
            field: Some("part".into()),
            ..err("not_found", format!("Not found: {id}; {hint}"))
        });
    }
    let field = if footprint.is_some() {
        "footprint"
    } else {
        "part"
    };
    let part = index.part(id, footprint).map_err(|e| bad(field, e))?;
    if part.pins.iter().any(|p| p.number.trim().is_empty()) {
        return Err(failed(format!("{id} has a pin without a number")));
    }
    sound(&part)?;
    Ok(part)
}
/// Library files are not ours: what the rest of the program relies on is checked.
fn sound(part: &Part) -> Res<()> {
    for pad in part.footprint.iter().flat_map(|f| &f.pads) {
        let sizes = [Some(pad.size), pad.drill.as_ref().map(|d| d.size)];
        if sizes.iter().flatten().any(|s| s.x.0 <= 0 || s.y.0 <= 0) {
            let n = &pad.number;
            return Err(failed(format!("Pad {n} of the footprint has no size")));
        }
    }
    if !serde_json::to_value(part).is_ok_and(|v| io::points_within(&v, MAX_POINT)) {
        return Err(failed("A coordinate of the library part is out of range"));
    }
    Ok(())
}
/// Copies a library part into the project, or finds the copy that is already there.
fn add(p: &mut Arc<Project>, id: &str, footprint: Option<&str>, access: &Access) -> Res<PartId> {
    let mut part = load(id, footprint.filter(|f| !f.is_empty()), &access.cancel)?;
    if footprint == Some("") {
        part.footprint = None;
        part.fields.remove("footprint");
    }
    let key = |x: &Part| ["library", "footprint"].map(|k| x.fields.get(k).cloned());
    let wanted = key(&part);
    if let Some((id, _)) = p.parts.iter().find(|(_, x)| key(x) == wanted) {
        return Ok(*id);
    }
    // The name of a power symbol is its net.
    if part.prefix != "#PWR" && find(p, &part.name).is_some() {
        part.name = id.into();
        rename(p, &mut part);
    }
    let new = PartId::new();
    Arc::make_mut(p).parts.insert(new, part);
    Ok(new)
}
/// Gives a new part a name of its own.
fn rename(p: &Project, part: &mut Part) {
    let mut taken = p.parts.values().map(|x| x.name.to_lowercase()).collect();
    part.name = cc_net::unique_name(&part.name, &mut taken);
}
/// Changes the part of these symbols only: other symbols with the same part keep theirs.
fn change(p: &mut Arc<Project>, ids: &[SymbolId], edit: impl Fn(&mut Part)) -> Res<()> {
    let p = Arc::make_mut(p);
    let mut users: BTreeMap<PartId, BTreeSet<SymbolId>> = BTreeMap::new();
    for id in ids {
        let mut all = p.sheets.values().filter_map(|s| s.symbols.get(id));
        let s = all.next().ok_or_else(|| missing("symbol"))?;
        users.entry(s.part).or_default().insert(*id);
    }
    for (part, ids) in users {
        let old = p.parts.get(&part).ok_or_else(|| missing("part"))?;
        if old.prefix.starts_with('#') {
            let message = format!("{} is a power symbol, not a part", old.name);
            return Err(err("not_a_part", message));
        }
        let mut new = old.clone();
        edit(&mut new);
        let all = p.sheets.values().flat_map(|s| s.symbols.values());
        if new == *old || all.filter(|s| s.part == part).count() == ids.len() {
            p.parts.insert(part, new);
            continue;
        }
        let nameless = |x: &Part| Part {
            name: String::new(),
            ..x.clone()
        };
        let wanted = nameless(&new);
        let twin = p.parts.iter().find(|(_, x)| nameless(x) == wanted);
        let id = twin.map(|x| *x.0).unwrap_or_else(|| {
            rename(p, &mut new);
            PartId::new()
        });
        p.parts.entry(id).or_insert(new);
        for s in p.sheets.values_mut().flat_map(|s| &mut s.symbols) {
            if ids.contains(s.0) {
                s.1.part = id;
            }
        }
    }
    Ok(())
}
fn set_footprint(p: &mut Arc<Project>, q: SetFootprint, access: &Access) -> Res<Value> {
    if q.ids.is_empty() {
        return Err(bad("ids", "Name at least one symbol"));
    }
    let name = q.footprint;
    let mut footprint = None;
    if !name.is_empty() {
        let f = index_of(&[Some(&name)], &access.cancel)?.footprint(&name);
        let part = Part {
            footprint: Some(f.map_err(|e| bad("footprint", e))?),
            ..Part::default()
        };
        sound(&part)?;
        footprint = part.footprint;
    }
    let set = |fields: &mut BTreeMap<String, String>| {
        if name.is_empty() {
            fields.remove("footprint");
        } else {
            fields.insert("footprint".into(), name.clone());
        }
    };
    let q = SetFootprint {
        ids: crate::run::whole(p, q.ids).into_iter().collect(),
        footprint: name.clone(),
    };
    change(p, &q.ids, |part| {
        part.footprint.clone_from(&footprint);
        set(&mut part.fields);
    })?;
    let mut unmatched = BTreeSet::new();
    let project = Arc::make_mut(p);
    for (id, s) in project.sheets.values_mut().flat_map(|s| &mut s.symbols) {
        if !q.ids.contains(id) {
            continue;
        }
        set(&mut s.fields);
        if let (Some(f), Some(part)) = (&footprint, project.parts.get(&s.part)) {
            let pads: HashSet<&String> = f.pads.iter().map(|p| &p.number).collect();
            let lost = part.pins.iter().filter(|p| !pads.contains(&p.number));
            unmatched.extend(lost.map(|p| format!("{}.{}", s.designator, p.number)));
        }
    }
    Ok(json!({"pins_without_pad": unmatched}))
}

fn model_text(path: &Path, access: &Access) -> Res<String> {
    let path = access.check(path)?;
    if std::fs::metadata(&path).map_err(failed)?.len() > 32_000_000 {
        return Err(bad("path", "The file is larger than 32 MB"));
    }
    let bytes = std::fs::read(path).map_err(failed)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
fn spice_models(q: ModelFile, access: &Access) -> Res<Value> {
    let all = models::list(&model_text(&q.path, access)?).map_err(|e| bad("path", e))?;
    let row = |m: &models::Model| json!({"name": m.name, "kind": m.kind, "pins": m.pins});
    Ok(json!({"models": all.iter().map(row).collect::<Vec<_>>()}))
}
fn set_model(p: &mut Arc<Project>, q: SetModel, access: &Access) -> Res<Value> {
    let symbol = p.sheets.values().find_map(|s| s.symbols.get(&q.id));
    let pid = symbol.ok_or_else(|| missing("symbol"))?.part;
    let part = p.parts.get(&pid).ok_or_else(|| missing("part"))?;
    let field = if q.path.is_some() { "path" } else { "card" };
    let stored = q.path.is_none() && q.card.is_none();
    let text = match (&q.path, &q.card) {
        (Some(_), Some(_)) => return Err(bad("card", "Give either path or card, not both")),
        (Some(path), None) => Some(model_text(path, access)?),
        (None, Some(card)) => Some(card.clone()).filter(|c| !c.trim().is_empty()),
        // Only the pins change.
        (None, None) => {
            let old = part.spice.as_ref().and_then(|m| m.card.clone());
            Some(old.ok_or_else(|| bad("path", "Give a model file (path) or its text (card)"))?)
        }
    };
    let mut pins = json!({});
    let mut model = None;
    if let Some(text) = text {
        let all = models::list(&text).map_err(|e| bad(field, e))?;
        let name = match (&q.name, all.as_slice()) {
            (Some(n), _) => n,
            (None, []) => return Err(bad(field, "There is no .model or .subckt in it")),
            // In a stored card the first model is the part's own.
            (None, [one, rest @ ..]) if rest.is_empty() || stored => &one.name,
            _ => {
                let few: Vec<&str> = all.iter().take(20).map(|m| m.name.as_str()).collect();
                let message = format!("Choose one of the models: {}", few.join(", "));
                return Err(bad("name", message));
            }
        };
        let (found, card) = models::card(&text, name).map_err(|e| bad(field, e))?;
        let element = found.element().ok_or_else(|| {
            let kind = &found.kind;
            bad("name", format!("{name} is a {kind} model, not a part"))
        })?;
        let nodes = nodes(part, &found, q.nodes)?;
        pins = found
            .pins
            .into_iter()
            .zip(nodes.iter().map(|n| json!(n)))
            .collect();
        model = Some(SpiceModel {
            element,
            nodes,
            card: Some(card),
        });
    }
    let ids = p.component(q.id);
    change(p, &ids, |part| part.spice.clone_from(&model))?;
    // An override would keep the new model from being used.
    crate::run::each(Arc::make_mut(p), &ids, |s| s.spice_override = None);
    Ok(json!({"pins": pins}))
}
/// The symbol pin for every model pin.
fn nodes(part: &Part, model: &models::Model, given: Option<Vec<String>>) -> Res<Vec<String>> {
    let own = part.pins.iter();
    let own: Vec<String> = own.map(|p| format!("{} ({})", p.number, p.name)).collect();
    let help = format!(
        "model pins: {}; symbol pins: {}",
        model.pins.join(", "),
        own.join(", ")
    );
    // Stacked pins with one name are one connection; the same name in two places is not.
    let by_name = |name: &str| {
        let same = |p: &&Pin| p.name.eq_ignore_ascii_case(name);
        let first = part.pins.iter().find(same)?;
        let mut all = part.pins.iter().filter(same);
        all.all(|p| p.at == first.at).then_some(first)
    };
    let mos = matches!(model.kind.as_str(), "NMOS" | "PMOS");
    let Some(mut given) = given else {
        let pin = |n: &String| {
            let alias = match (model.kind.as_str(), n.as_str()) {
                // A three-pin transistor has its body on the source.
                ("NMOS" | "PMOS", "B") => "S",
                ("D", "A") => "+",
                ("D", "K") => "-",
                (_, n) => n,
            };
            let pin = by_name(n).or_else(|| by_name(alias));
            pin.map(|p| p.number.clone()).ok_or_else(|| {
                let message = format!("Model pin {n} matches no single symbol pin; give nodes");
                bad("nodes", format!("{message} ({help})"))
            })
        };
        return model.pins.iter().map(pin).collect();
    };
    if mos && given.len() == 3 {
        given.extend(given.last().cloned());
    }
    if given.len() != model.pins.len() {
        let n = model.pins.len();
        return Err(bad("nodes", format!("Give {n} nodes ({help})")));
    }
    let pin = |n: String| {
        let want = n.strip_prefix('@').unwrap_or(&n);
        let numbered = part.pins.iter().find(|p| p.number == want);
        match numbered.or_else(|| by_name(want)) {
            _ if n == "0" => Ok(n),
            Some(p) => Ok(p.number.clone()),
            None => Err(bad("nodes", format!("No single symbol pin {n} ({help})"))),
        }
    };
    given.into_iter().map(pin).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;

    fn session() -> Session {
        let mut s = Session::new(Project::default());
        s.execute("project.new", &json!({})).unwrap();
        s
    }
    /// False with a note when KiCad is not installed.
    fn installed_libraries() -> bool {
        let found = index(&Cancel::default()).is_ok_and(|i| !i.entries.is_empty());
        if !found {
            eprintln!("skipped: no KiCad libraries installed");
        }
        found
    }
    fn place(s: &mut Session, part: &str, x: i64, y: i64) -> Value {
        let at = json!({"x": x * 2_540_000, "y": y * 2_540_000});
        s.execute("schematic.place", &json!({"part": part, "at": at}))
            .unwrap()
    }
    fn part_of<'a>(s: &'a Session, placed: &Value) -> &'a Part {
        let id: SymbolId = serde_json::from_value(placed["id"].clone()).unwrap();
        let p = s.project();
        let symbol = p.sheets.values().find_map(|s| s.symbols.get(&id)).unwrap();
        &p.parts[&symbol.part]
    }

    #[test]
    fn from_search_to_board() {
        if !installed_libraries() {
            return;
        }
        let mut s = session();
        let run = |s: &mut Session, id: &str, v: Value| s.execute(id, &v).unwrap();
        let v = run(
            &mut s,
            "library.search",
            json!({"query": "lm358", "installed": true}),
        );
        assert_eq!(
            (
                v["installed_error"].as_str(),
                v["parts"][0]["pins"].as_u64()
            ),
            (None, Some(8))
        );
        let lm = v["parts"][0]["id"].clone();
        assert_eq!(lm, "Amplifier_Operational:LM358");
        let soic = "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm";
        let v = run(
            &mut s,
            "library.footprints",
            json!({"part": lm, "limit": 1000}),
        );
        assert!(
            v["footprints"].as_array().unwrap().contains(&json!(soic)),
            "{v}"
        );
        let v = run(
            &mut s,
            "library.add",
            json!({"part": lm, "footprint": soic}),
        );
        let u = place(&mut s, v["id"].as_str().unwrap(), 0, 0);
        assert_eq!(u["designator"], "U1");
        let (r1, r2) = (
            place(&mut s, "Device:R", 30, 0),
            place(&mut s, "Device:R", 40, 0),
        );
        let gnd = [
            place(&mut s, "power:GND", 30, 10),
            place(&mut s, "power:GND", 50, 20),
        ];
        let vcc = [
            place(&mut s, "power:+5V", 40, -10),
            place(&mut s, "power:+5V", 60, -20),
        ];
        // Two of each, one part of each.
        assert_eq!(s.project().parts.len(), 4);
        assert_eq!(part_of(&s, &r1).spice.as_ref().unwrap().element, 'R');
        let erc = run(&mut s, "erc.run", json!({})).to_string();
        assert!(erc.contains("missing-value"), "a resistor needs a value");
        let r = "Resistor_SMD:R_0805_2012Metric";
        let v = json!({"ids": [r1["id"], r2["id"]], "footprint": r});
        let v = run(&mut s, "schematic.set_footprint", v);
        assert_eq!(v["pins_without_pad"], json!([]));
        for x in [&r1, &r2] {
            let v = json!({"id": x["id"], "key": "value", "value": "10k"});
            run(&mut s, "schematic.set_field", v);
        }
        let name = |v: &Value| v["designator"].as_str().unwrap().to_string();
        for (from, to) in [
            ("U1.1".to_string(), "R1.1".to_string()),
            ("R1.2".into(), format!("{}.1", name(&gnd[0]))),
            ("U1.4".into(), format!("{}.1", name(&gnd[1]))),
            ("U1.8".into(), format!("{}.1", name(&vcc[0]))),
            ("R2.1".into(), format!("{}.1", name(&vcc[1]))),
        ] {
            run(&mut s, "schematic.connect", json!({"from": from, "to": to}));
        }
        run(&mut s, "board.update_from_schematic", json!({}));
        let board = s.project().board.as_ref().unwrap();
        let on = |d: &str| {
            let mut all = board.footprints.values();
            all.find(|f| f.designator == d).unwrap()
        };
        assert_eq!(board.footprints.len(), 3, "power symbols are not parts");
        let (u, r1, r2) = (on("U1"), on("R1"), on("R2"));
        assert_eq!(
            (u.footprint.name.as_str(), u.footprint.pads.len()),
            (soic, 8)
        );
        assert_eq!(
            (r1.footprint.name.as_str(), r1.footprint.pads.len()),
            (r, 2)
        );
        assert!(!u.footprint.models.is_empty() && !r1.footprint.models.is_empty());
        assert_eq!(
            (u.nets["4"].0.as_str(), r1.nets["2"].0.as_str()),
            ("0", "0")
        );
        assert_eq!(
            (u.nets["8"].0.as_str(), r2.nets["1"].0.as_str()),
            ("+5V", "+5V")
        );
        assert_eq!(u.nets["1"], r1.nets["1"]);
        assert_ne!(u.nets["1"], u.nets["2"]);
        // Every pin of the symbol has a pad.
        assert!(
            u.footprint
                .pads
                .iter()
                .all(|p| u.nets.contains_key(&p.number))
        );
        let erc = run(&mut s, "erc.run", json!({})).to_string();
        assert!(
            !erc.contains("missing-value") && !erc.contains("no-ground"),
            "{erc}"
        );
    }
    #[test]
    fn units_follow_the_footprint_of_their_component() {
        if !installed_libraries() {
            return;
        }
        let mut s = session();
        let run = |s: &mut Session, id: &str, v: Value| s.execute(id, &v).unwrap();
        let unit = |n: u8| json!({"part": "Amplifier_Operational:LM358", "unit": n, "at": Pt::new(i64::from(n) * 25_400_000, 0), "designator": "U7"});
        let a = run(&mut s, "schematic.place", unit(1));
        let soic = "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm";
        run(
            &mut s,
            "schematic.set_footprint",
            json!({"ids": [a["id"]], "footprint": soic}),
        );
        let b = run(&mut s, "schematic.place", unit(2));
        assert!(std::ptr::eq(part_of(&s, &a), part_of(&s, &b)));
    }

    #[test]
    fn a_footprint_changes_only_the_named_symbols() {
        if !installed_libraries() {
            return;
        }
        let mut s = session();
        let all: Vec<Value> = (0..3)
            .map(|i| place(&mut s, "Device:C", i * 10, 0))
            .collect();
        let set = |s: &mut Session, id: &Value, f: &str| {
            s.execute(
                "schematic.set_footprint",
                &json!({"ids": [id["id"]], "footprint": f}),
            )
        };
        let small = "Capacitor_SMD:C_0402_1005Metric";
        set(&mut s, &all[0], small).unwrap();
        set(&mut s, &all[1], small).unwrap();
        assert_eq!(s.project().parts.len(), 2, "both use one copy");
        assert!(part_of(&s, &all[2]).footprint.is_none());
        let before = s.project().clone();
        assert!(set(&mut s, &all[0], "Capacitor_SMD:Nope").is_err());
        let v = set(&mut s, &all[2], "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm").unwrap();
        assert_eq!(v["pins_without_pad"], json!([]));
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.project(), &before);
        set(&mut s, &all[0], "").unwrap();
        assert!(part_of(&s, &all[0]).footprint.is_none());
        let gnd = place(&mut s, "power:GND", 0, 20);
        assert_eq!(set(&mut s, &gnd, small).unwrap_err().code, "not_a_part");
        let e = s.execute("library.add", &json!({"part": "Device:Nope"}));
        assert_eq!(e.unwrap_err().code, "not_found");
    }
    #[test]
    fn models_are_attached_to_one_symbol() {
        let mut s = session();
        let (a, b) = (
            place(&mut s, "2N3904", 0, 0),
            place(&mut s, "2N3904", 20, 0),
        );
        let dir = std::env::temp_dir().join(format!("cc-parts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.lib");
        let text = ".model Q9 NPN(BF=77)\n.subckt amp 1 2 3 4\nR1 1 2 1\nQ1 3 2 1 Q9\n.ends\n\
                    .subckt bad 1 2\n.include /etc/passwd\n.ends\n.model RR R(TC1=1)\n";
        std::fs::write(&path, text).unwrap();
        let v = s.execute("library.spice_models", &json!({"path": path}));
        assert_eq!(
            v.unwrap()["models"][1],
            json!({"name": "amp", "kind": "SUBCKT", "pins": ["1", "2", "3", "4"]})
        );
        let mut set = |v: Value| {
            let mut all = json!({"id": a["id"], "path": path});
            all.as_object_mut()
                .unwrap()
                .extend(v.as_object().unwrap().clone());
            all.as_object_mut().unwrap().retain(|_, v| !v.is_null());
            s.execute("schematic.set_model", &all)
        };
        for (bad, field) in [
            (json!({}), "name"),
            (json!({"name": "bad", "nodes": ["1", "2"]}), "path"),
            (json!({"name": "RR"}), "name"),
            // Node numbers of a model say nothing about the pins of a package.
            (json!({"name": "amp"}), "nodes"),
            (json!({"name": "amp", "nodes": ["1", "2", "3"]}), "nodes"),
            (
                json!({"name": "amp", "nodes": ["1", "2", "3", "9"]}),
                "nodes",
            ),
            (
                json!({"path": null, "card": ".control\nquit\n.endc"}),
                "card",
            ),
        ] {
            let e = set(bad.clone()).unwrap_err();
            assert_eq!(e.field.as_deref(), Some(field), "{bad}: {}", e.message);
        }
        let v = set(json!({"name": "q9"})).unwrap();
        assert_eq!(v["pins"], json!({"C": "3", "B": "1", "E": "2"}));
        let (one, two) = (part_of(&s, &a).clone(), part_of(&s, &b).clone());
        assert_eq!(
            one.spice.as_ref().unwrap().card.as_deref(),
            Some(".model Q9 NPN(BF=77)")
        );
        assert_ne!((&one.spice, &one.name), (&two.spice, &two.name));
        let v = json!({"id": b["id"], "card": ".model Q9 NPN(BF=1)"});
        // The same name with other values: each part keeps its own.
        s.execute("schematic.set_model", &v).unwrap();
        let card = |v: &Value| part_of(&s, v).spice.clone().unwrap().card;
        assert_ne!(card(&a), card(&b));
        let v = json!({"id": a["id"], "path": path, "name": "amp", "nodes": ["1", "B", "3", "0"]});
        s.execute("schematic.set_model", &v).unwrap();
        let m = part_of(&s, &a).spice.clone().unwrap();
        assert_eq!((m.element, m.nodes.join(" ")), ('X', "1 1 3 0".into()));
        assert!(m.card.unwrap().contains("Q9 NPN"));
        s.execute("schematic.set_model", &json!({"id": a["id"], "card": ""}))
            .unwrap();
        assert!(part_of(&s, &a).spice.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn the_deck_refuses_commands_in_an_attached_card() {
        let mut s = session();
        let r = place(&mut s, "2N3904", 0, 0);
        let mut part = part_of(&s, &r).clone();
        for bad in [
            ".control\nshell ls\n.endc",
            ".include x",
            "*#shell ls",
            ".lib a b",
        ] {
            part.name = "Bad".into();
            part.spice.as_mut().unwrap().card = Some(format!(".model X NPN\n{bad}"));
            let mut t = s.clone();
            let v = t
                .execute("library.part_save", &json!({"part": part}))
                .unwrap();

            place(&mut t, v["id"].as_str().unwrap(), 20, 0);
            place(&mut t, "GND", 20, 1);
            let e = t.execute("sim.deck", &json!({})).unwrap_err();
            assert!(e.message.contains("not allowed"), "{}", e.message);
        }
    }
    #[test]
    fn a_kicad_divider_is_simulated() {
        if !installed_libraries() || cc_spice::version().is_none() {
            return;
        }
        let mut s = session();
        place(&mut s, "Simulation_SPICE:VDC", 0, 0);
        for x in [10, 20] {
            let v = place(&mut s, "Device:R", x, 0);
            let v = json!({"id": v["id"], "key": "value", "value": "1k"});
            s.execute("schematic.set_field", &v).unwrap();
        }
        let d = place(&mut s, "Device:D", 30, 0);
        assert_eq!(part_of(&s, &d).spice.as_ref().unwrap().nodes, ["2", "1"]);
        let g = place(&mut s, "power:GND", 0, 10);
        let g = format!("{}.1", g["designator"].as_str().unwrap());
        let v = json!({"id": s.project().sheets.values().flat_map(|s| &s.symbols)
            .find(|x| x.1.designator == "V1").unwrap().0, "key": "value", "value": "10"});
        s.execute("schematic.set_field", &v).unwrap();
        for (a, b) in [
            ("V1.1", "R1.1"),
            ("R1.2", "R2.1"),
            ("R2.2", &g),
            ("V1.2", &g),
            ("D1.2", "R2.1"),
            ("D1.1", &g),
        ] {
            s.execute("schematic.connect", &json!({"from": a, "to": b}))
                .unwrap();
        }
        let v = s.execute("sim.run", &json!({"analysis": "Op"})).unwrap();
        // The diode holds the middle at its forward voltage.
        let volts = v["vectors"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, _)| k.starts_with("v("));
        let volts: Vec<f64> = volts.map(|(_, v)| v[0].as_f64().unwrap()).collect();
        assert!(volts.iter().any(|v| (v - 10.0).abs() < 1e-6), "{v}");
        assert!(volts.iter().any(|v| (0.5..0.9).contains(v)), "{v}");
    }
}
