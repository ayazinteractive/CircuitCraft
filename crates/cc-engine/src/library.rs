//! Parts stored in the project.
use crate::rules::free_name;
use crate::run::{MAX_POINT, Res, bad, err, failed, follow, missing, params, parse, pins};
use crate::{Access, CommandSpec, Effect};
use cc_library::own::{self, Library};
use cc_library::wizard::Request;
use cc_model::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

params! {
    PartSave { id: Option<PartId>, part: Part }
    Check { part: String }
    Empty { }
    Create { library: String }
    Rename { library: String, name: String }
    Store { part: String, library: String, note: Option<String>, #[serde(default)] overwrite: bool }
    Copy { part: String, library: String, #[serde(default)] r#move: bool, #[serde(default)] overwrite: bool }
    Delete { part: String }
    Restore { part: String, version: String }
    Parts { parts: Option<Vec<String>> }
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
        "library.footprint_wizard",
        "Footprint wizard",
        "footprint",
        Edit,
        r#"{"type":"object","description":"Makes a footprint after IPC-7351B from the dimensions of the datasheet. Lengths are a number in mm, a text such as \"5.8-6.2\" or \"6±0.2\", or [smallest, largest]; give the tolerances, the pads depend on them. The result lists under assumed what was left out and stayed typical. Without part and name nothing is changed. Run board.update_from_schematic afterwards","properties":{"package":{"type":"string","enum":["chip","moulded","melf","sot23","sot223","soic","qfp","qfn","dfn","bga","dip","sip","header","connector"],"description":"soic is every package with gull-wing leads on two sides"},"part":{"type":"string","description":"Id or name of the project part that gets the footprint"},"name":{"type":"string","description":"Name of a new project part with this footprint and a plain symbol"},"density":{"type":"string","enum":["A","B","C"],"description":"A most copper, B nominal (default), C least"},"pins":{"type":"integer","minimum":1,"description":"Without the exposed pad. SOT-223: 3 with the tab on pin 2, 4 with the tab on pin 4"},"pins_left":{"type":"integer","description":"QFP, QFN: pins on the left side; default a quarter"},"rows":{"type":"integer","description":"BGA: rows; header and connector: pins side by side"},"columns":{"type":"integer","description":"BGA"},"empty_middle":{"type":"array","items":{"type":"integer","minimum":0},"minItems":2,"maxItems":2,"description":"BGA: [columns, rows] in the middle without balls"},"numbering":{"type":"string","enum":["across","down"],"description":"Header and connector; default across the rows"},"pitch":{"type":["number","string","array"]},"row_pitch":{"type":["number","string","array"],"description":"Default: pitch"},"body_width":{"type":["number","string","array"],"description":"From left to right; pin 1 is at the top left"},"body_length":{"type":["number","string","array"]},"height":{"type":["number","string","array"]},"lead_span":{"type":["number","string","array"],"description":"Tip to tip over the leads or terminals; DIP: between the rows"},"lead_length":{"type":["number","string","array"],"description":"The part of the lead or terminal that is soldered"},"lead_width":{"type":["number","string","array"],"description":"Width of the lead or terminal; diameter of a round lead or a ball"},"tab_width":{"type":["number","string","array"],"description":"SOT-223"},"exposed_pad":{"type":"array","items":{"type":"number","minimum":0},"minItems":2,"maxItems":2,"description":"[x, y] in mm; soic, qfp, qfn, dfn"}},"required":["package"],"additionalProperties":false}"#
    ),
    command!(
        "library.check",
        "Check part",
        "check",
        Read,
        r#"{"type":"object","description":"Numbers, pins without pads, overlapping pads, pin 1, courtyard and origin","properties":{"part":{"type":"string","description":"Library:Symbol, or the id or name of a project part"}},"required":["part"],"additionalProperties":false}"#
    ),
    command!(
        "library.own",
        "List own libraries",
        "library",
        Read,
        r#"{"type":"object","description":"The user's own libraries, which can be changed, with their parts and old versions","properties":{},"additionalProperties":false}"#
    ),
    command!(
        "library.create",
        "New library",
        "new",
        File,
        r#"{"type":"object","properties":{"library":{"type":"string"}},"required":["library"],"additionalProperties":false}"#
    ),
    command!(
        "library.rename",
        "Rename library",
        "edit",
        File,
        r#"{"type":"object","description":"Parts of the open project follow; other projects keep the old name","properties":{"library":{"type":"string"},"name":{"type":"string"}},"required":["library","name"],"additionalProperties":false}"#
    ),
    command!(
        "library.store",
        "Save part to library",
        "save",
        File,
        r#"{"type":"object","description":"Copies a project part with its footprint into an own library","properties":{"part":{"type":"string","description":"Id or name of a project part"},"library":{"type":"string"},"note":{"type":"string","description":"What changed"},"overwrite":{"type":"boolean","description":"Replace the part of this name; the old one stays as a version"}},"required":["part","library"],"additionalProperties":false}"#
    ),
    command!(
        "library.copy",
        "Copy part to library",
        "copy",
        File,
        r#"{"type":"object","properties":{"part":{"type":"string","description":"Library:Symbol"},"library":{"type":"string","description":"An own library"},"move":{"type":"boolean","description":"Take it out of the library it is in, which has to be an own one"},"overwrite":{"type":"boolean"}},"required":["part","library"],"additionalProperties":false}"#
    ),
    command!(
        "library.remove",
        "Remove part from library",
        "delete",
        Destructive,
        r#"{"type":"object","description":"Its last state stays among the old versions","properties":{"part":{"type":"string","description":"Library:Symbol of an own library"}},"required":["part"],"additionalProperties":false}"#
    ),
    command!(
        "library.restore",
        "Restore version",
        "undo",
        File,
        r#"{"type":"object","properties":{"part":{"type":"string","description":"Library:Symbol of an own library"},"version":{"type":"string","description":"From library.own"}},"required":["part","version"],"additionalProperties":false}"#
    ),
    command!(
        "library.compare",
        "Compare parts with library",
        "search",
        Read,
        r#"{"type":"object","description":"Which project parts differ from their library, and in what: the preview of library.update","properties":{"parts":{"type":"array","items":{"type":"string"},"description":"Ids or names of project parts; default all"}},"additionalProperties":false}"#
    ),
    command!(
        "library.update",
        "Update parts from library",
        "refresh",
        Edit,
        r#"{"type":"object","description":"Replaces project parts by what their library has now, in all their places. Run board.update_from_schematic afterwards","properties":{"parts":{"type":"array","items":{"type":"string"},"description":"Ids or names of project parts; default all that differ"}},"additionalProperties":false}"#
    ),
];
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "library.footprint_wizard" => wizard(next, v),
        "library.check" => parse::<Check>(v).and_then(|q| {
            let part = match find(next, &q.part) {
                Some(id) => next.parts.get(&id).cloned().unwrap_or_default(),
                None => {
                    let found = index(access)?.part(&q.part, None);
                    found.map_err(|e| bad("part", e))?
                }
            };
            Ok(json!({"findings": findings(&part)}))
        }),
        "library.own" => parse::<Empty>(v).and_then(|_| list()),
        "library.create" => parse::<Create>(v).and_then(|q| {
            let l = Library::create(&root(access)?, &q.library).map_err(|e| bad("library", e))?;
            cc_library::refresh_shared(&l.file);
            Ok(json!({"library": l.name, "path": l.file}))
        }),
        "library.rename" => parse(v).and_then(|q| rename(next, q, access)),
        "library.store" => parse(v).and_then(|q| store(next, q, access)),
        "library.copy" => parse(v).and_then(|q| copy(q, access)),
        "library.remove" => parse::<Delete>(v).and_then(|q| {
            let (l, name) = own_part(&q.part, access)?;
            l.remove(&name).map_err(|e| bad("part", e))?;
            cc_library::refresh_shared(&l.file);
            Ok(json!({}))
        }),
        "library.restore" => parse::<Restore>(v).and_then(|q| {
            let (l, name) = own_part(&q.part, access)?;
            let version = l
                .restore(&name, &q.version)
                .map_err(|e| bad("version", e))?;
            cc_library::refresh_shared(&l.file);
            Ok(json!({"version": version}))
        }),
        "library.compare" => parse(v).and_then(|q| {
            let all = compared(next, q, access)?;
            let row = |c: &own::Compared| {
                json!({"id": c.id, "name": c.name, "library": c.library,
                    "found": c.part.is_some(), "differences": c.differences})
            };
            let (same, other): (Vec<_>, Vec<_>) =
                all.iter().partition(|c| c.differences.is_empty());
            Ok(json!({"same": same.len(), "parts": other.into_iter().map(row).collect::<Vec<_>>()}))
        }),
        "library.update" => parse(v).and_then(|q| update(next, q, access)),
        _ => return None,
    })
}
/// The folder of the user's libraries, if this caller may write there.
fn root(access: &Access) -> Res<PathBuf> {
    let dir = own::root().ok_or_else(|| failed("No home folder; set CIRCUITCRAFT_LIBRARIES"))?;
    access.check(&dir)?;
    Ok(dir)
}
fn index(access: &Access) -> Res<Arc<cc_library::Index>> {
    cc_library::open_default(&access.cancel).map_err(|e| err("library", e))
}
/// A project part by id or name.
fn find(p: &Project, key: &str) -> Option<PartId> {
    let hit = |(id, x): &(&PartId, &Part)| x.name == key || String::from(**id) == key;
    p.parts.iter().find(hit).map(|x| *x.0)
}
fn project_part(p: &Project, key: &str, field: &str) -> Res<PartId> {
    find(p, key).ok_or_else(|| bad(field, format!("The project has no part {key}")))
}
/// "Library:Symbol" of an own library.
fn own_part(id: &str, access: &Access) -> Res<(Library, String)> {
    let (library, name) = id
        .split_once(':')
        .ok_or_else(|| bad("part", "Name the part as Library:Symbol"))?;
    let l = Library::open(&root(access)?, library).map_err(|e| bad("part", e))?;
    Ok((l, name.into()))
}
fn findings(part: &Part) -> Vec<Value> {
    let all = cc_library::checks::check(part);
    let row = |f: Finding| json!({"severity": f.severity, "code": f.code, "message": f.message});
    all.into_iter().map(row).collect()
}
fn wizard(next: &mut Arc<Project>, v: &Value) -> Res<Value> {
    let mut v = v.clone();
    let mut take = |key: &str| {
        let taken = v.as_object_mut().and_then(|o| o.remove(key));
        let text = |x: Value| {
            x.as_str()
                .map(String::from)
                .ok_or_else(|| bad(key, "Expected a text"))
        };
        taken.map(text).transpose()
    };
    let (part, name) = (take("part")?, take("name")?);
    if part.is_some() && name.is_some() {
        return Err(bad("name", "Give either part or name, not both"));
    }
    let request = parse::<Request>(&v)?;
    let (wizard, assumed) = request.wizard().map_err(|(field, e)| bad(field, e))?;
    let f = wizard.build().map_err(failed)?;
    let pads: Vec<Value> = f
        .pads
        .iter()
        .filter(|p| !p.number.is_empty())
        .take(200)
        .map(|p| {
            json!([
                p.number,
                p.at.x.to_mm(),
                p.at.y.to_mm(),
                p.size.x.to_mm(),
                p.size.y.to_mm()
            ])
        })
        .collect();
    let mut out = json!({"footprint": f.name, "pads_mm": {"columns": ["number", "x", "y", "width", "height"], "rows": pads},
        "pad_count": f.pads.iter().filter(|p| !p.number.is_empty()).count(),
        "courtyard_mm": wizard.excess(), "assumed": assumed});
    if let Some([toe, heel, side]) = wizard.fillets() {
        out["fillets_mm"] = json!({"toe": toe, "heel": heel, "side": side});
    }
    if let Some(d) = f.pads.iter().find_map(|p| p.drill.as_ref()) {
        out["drill_mm"] = json!(d.size.x.to_mm());
    }
    let look = part.is_none() && name.is_none();
    let (id, mut new) = match (&part, name) {
        (Some(key), _) => {
            let id = project_part(next, key, "part")?;
            (Some(id), next.parts.get(&id).cloned().unwrap_or_default())
        }
        (None, Some(name)) => (
            None,
            Part {
                name,
                prefix: "U".into(),
                ..Default::default()
            },
        ),
        // Nothing is stored, but the findings are those of storing.
        (None, None) => (
            None,
            Part {
                name: f.name.clone(),
                prefix: "U".into(),
                ..Default::default()
            },
        ),
    };
    new.fields.insert("footprint".into(), f.name.clone());
    new.footprint = Some(f);
    if id.is_none() {
        cc_library::shape::box_symbol(&mut new);
    }
    out["findings"] = json!(findings(&new));
    if look {
        return Ok(out);
    }
    out["id"] = part_save(next, PartSave { id, part: new })?["id"].take();
    Ok(out)
}
fn list() -> Res<Value> {
    let dir = own::root().ok_or_else(|| failed("No home folder; set CIRCUITCRAFT_LIBRARIES"))?;
    let library = |l: Library| {
        let part = |name: &String| {
            let old = l.versions(name).into_iter();
            let old =
                old.map(|o| json!({"version": o.version, "note": o.note, "replaced": o.replaced}));
            let now = l.part(name).unwrap_or_default();
            json!({"id": format!("{}:{name}", l.name), "version": now.fields.get(own::VERSION),
                "note": now.fields.get(own::NOTE), "old": old.collect::<Vec<_>>()})
        };
        match l.parts() {
            Ok(names) => {
                json!({"library": l.name, "parts": names.iter().map(part).collect::<Vec<_>>()})
            }
            Err(e) => json!({"library": l.name, "problem": e}),
        }
    };
    let all: Vec<Value> = Library::all(&dir).into_iter().map(library).collect();
    Ok(json!({"folder": dir, "libraries": all}))
}
fn rename(next: &mut Arc<Project>, q: Rename, access: &Access) -> Res<Value> {
    let root = root(access)?;
    let old = Library::open(&root, &q.library).map_err(|e| bad("library", e))?;
    let new = old.rename(&root, &q.name).map_err(|e| bad("name", e))?;
    cc_library::refresh_shared(&old.file);
    cc_library::refresh_shared(&new.file);
    let start = format!("{}:", old.name);
    let uses = |x: &Part| x.fields.values().any(|v| v.starts_with(&start));
    if next.parts.values().any(uses) {
        for part in Arc::make_mut(next).parts.values_mut() {
            for key in ["library", "footprint"] {
                if let Some(v) = part.fields.get_mut(key)
                    && let Some(name) = v.strip_prefix(&start)
                {
                    *v = format!("{}:{name}", new.name);
                }
            }
        }
    }
    Ok(json!({"library": new.name, "path": new.file}))
}
/// Refuses to replace a part without a word.
fn free(l: &Library, name: &str, overwrite: bool) -> Res<()> {
    let there = l.parts().map_err(failed)?.iter().any(|n| n == name);
    if there && !overwrite {
        let text = format!(
            "{} has a part {name}; set overwrite to replace it, the old one stays as a version",
            l.name
        );
        return Err(err("exists", text));
    }
    Ok(())
}
fn store(next: &mut Arc<Project>, q: Store, access: &Access) -> Res<Value> {
    let id = project_part(next, &q.part, "part")?;
    let mut part = next
        .parts
        .get(&id)
        .cloned()
        .ok_or_else(|| missing("part"))?;
    let l = Library::open(&root(access)?, &q.library).map_err(|e| bad("library", e))?;
    // The copy of "Device:R" with another footprint is called "Device:R" or "Device:R_2" in the project.
    let from = part.fields.get("library").and_then(|l| l.split_once(':'));
    if let (Some((_, symbol)), Some((_, name))) = (from, part.name.split_once(':'))
        && name.starts_with(symbol)
    {
        part.name = name.into();
    }
    let all = cc_library::checks::check(&part);
    if let Some(f) = all.iter().find(|f| f.severity == Severity::Error) {
        return Err(bad(
            "part",
            format!("The part was not saved: {}", f.message),
        ));
    }
    free(&l, &part.name, q.overwrite)?;
    let version = l
        .save(&part, q.note.as_deref().unwrap_or_default())
        .map_err(failed)?;
    cc_library::refresh_shared(&l.file);
    // From now on this is where the part comes from.
    let saved = l.part(&part.name).map_err(failed)?;
    let project = Arc::make_mut(next);
    if let Some(x) = project.parts.get_mut(&id) {
        for key in ["library", "footprint", own::VERSION, own::NOTE] {
            match saved.fields.get(key) {
                Some(v) => x.fields.insert(key.into(), v.clone()),
                None => x.fields.remove(key),
            };
        }
        if let (Some(f), Some(own)) = (&mut x.footprint, saved.fields.get("footprint")) {
            f.name.clone_from(own);
        }
    }
    Ok(
        json!({"part": format!("{}:{}", l.name, part.name), "version": version, "findings": findings(&part)}),
    )
}
fn copy(q: Copy, access: &Access) -> Res<Value> {
    let l = Library::open(&root(access)?, &q.library).map_err(|e| bad("library", e))?;
    let (from, name) = q
        .part
        .split_once(':')
        .ok_or_else(|| bad("part", "Name the part as Library:Symbol"))?;
    if from == l.name {
        return Err(bad("library", format!("{name} is in {from} already")));
    }
    let source = q.r#move.then(|| own_part(&q.part, access)).transpose()?;
    let part = index(access)?
        .part(&q.part, None)
        .map_err(|e| bad("part", e))?;
    free(&l, name, q.overwrite)?;
    let part = Part {
        name: name.into(),
        ..part
    };
    let version = l
        .save(&part, &format!("Copied from {from}"))
        .map_err(failed)?;
    cc_library::refresh_shared(&l.file);
    if let Some((source, name)) = source {
        source.remove(&name).map_err(failed)?;
        cc_library::refresh_shared(&source.file);
    }
    Ok(json!({"part": format!("{}:{name}", l.name), "version": version}))
}
fn compared(p: &Project, q: Parts, access: &Access) -> Res<Vec<own::Compared>> {
    let mut only = BTreeSet::new();
    for key in q.parts.iter().flatten() {
        let id = project_part(p, key, "parts")?;
        if p.parts
            .get(&id)
            .is_none_or(|x| !x.fields.contains_key("library"))
        {
            return Err(bad("parts", format!("{key} is not from a library")));
        }
        only.insert(id);
    }
    let all = own::compare(p, index(access)?.as_ref(), &access.cancel);
    let mut all = all.ok_or_else(|| err("cancelled", "Comparing the parts was cancelled"))?;
    all.retain(|c| q.parts.is_none() || only.contains(&c.id));
    Ok(all)
}
fn update(next: &mut Arc<Project>, q: Parts, access: &Access) -> Res<Value> {
    let named = q.parts.is_some();
    let mut out = Vec::new();
    for c in compared(next, q, access)? {
        let Some(mut part) = c.part else {
            if named {
                return Err(bad(
                    "parts",
                    format!("{} is not in the libraries", c.library),
                ));
            }
            continue;
        };
        if c.differences.is_empty() {
            continue;
        }
        part.name.clone_from(&c.name);
        // The library knows no model for most parts; one attached in the project stays then.
        let old = next.parts.get(&c.id);
        if part.spice.is_none() {
            part.spice = old.and_then(|x| x.spice.clone());
        }
        part_save(
            next,
            PartSave {
                id: Some(c.id),
                part,
            },
        )?;
        out.push(json!({"id": c.id, "name": c.name, "differences": c.differences}));
    }
    Ok(json!({"updated": out}))
}
pub fn import_kicad(next: &mut Arc<Project>, path: PathBuf) -> Res<Value> {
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
        check(&part)?;
        if !serde_json::to_value(&part).is_ok_and(|v| io::points_within(&v, MAX_POINT)) {
            return Err(failed(format!(
                "{}: a coordinate is out of range",
                part.name
            )));
        }
        let id = PartId::new();
        out.push(json!({"id": id, "name": part.name, "pins": part.pins.len()}));
        p.parts.insert(id, part);
    }
    Ok(json!({"parts": out}))
}
pub(crate) fn check(part: &Part) -> Res<()> {
    let mut seen = BTreeSet::new();
    if part.units.len() == 1 || part.units.len() > 255 {
        return Err(bad("part.units", "A part has no units or 2 to 255 of them"));
    }
    if let Some(p) = part.pins.iter().find(|p| p.unit > part.unit_count()) {
        let message = format!("Pin {}: the part has no unit {}", p.number, p.unit);
        return Err(bad("part.pins", message));
    }
    for pin in &part.pins {
        if pin.number.trim().is_empty() {
            return Err(bad("part.pins", "Every pin needs a number"));
        }
        if !seen.insert(&pin.number) {
            return Err(bad(
                "part.pins",
                format!(
                    "Pin number {} is used twice; pin numbers must be unique",
                    pin.number
                ),
            ));
        }
    }
    for pad in part.footprint.iter().flat_map(|f| &f.pads) {
        let m = pad.margin;
        if m.mask.0.abs() > MAX_POINT
            || m.paste.0.abs() > MAX_POINT
            || !(-1.0..=1.0).contains(&m.paste_ratio)
        {
            return Err(bad(
                "part.footprint",
                format!(
                    "Pad {}: a margin of its openings is out of range",
                    pad.number
                ),
            ));
        }
        let sizes = [Some(pad.size), pad.drill.as_ref().map(|d| d.size)];
        if sizes
            .into_iter()
            .flatten()
            .any(|s| s.x.0 <= 0 || s.y.0 <= 0)
        {
            return Err(bad(
                "part.footprint",
                format!(
                    "Pad {}: size and drill must be greater than zero",
                    pad.number
                ),
            ));
        }
    }
    Ok(())
}
/// Adds or replaces a part. Placed footprints are copies, so the board stays as it is until it is updated.
pub fn part_save(next: &mut Arc<Project>, q: PartSave) -> Res<Value> {
    let mut part = q.part;
    if q.id.is_some_and(|id| !next.parts.contains_key(&id)) {
        return Err(missing("part"));
    }
    let others = next.parts.iter().filter(|(k, _)| Some(**k) != q.id);
    part.name = free_name(
        "part.name",
        &part.name,
        others.map(|(_, x)| x.name.as_str()),
    )?;
    if part.prefix.trim().is_empty() {
        return Err(bad(
            "part.prefix",
            "Prefix must not be empty, for example R or U",
        ));
    }
    check(&part)?;
    // The default id is 0, not a new one.
    #[allow(clippy::unwrap_or_default)]
    let id = q.id.unwrap_or_else(PartId::new);
    let p = Arc::make_mut(next);
    let before: Vec<_> = p.sheets.keys().map(|k| (*k, pins(p, *k))).collect();
    p.parts.insert(id, part);
    for (sheet, before) in before {
        let users: BTreeSet<SymbolId> = p.sheets[&sheet]
            .symbols
            .iter()
            .filter(|(_, s)| s.part == id)
            .map(|(k, _)| *k)
            .collect();
        follow(p, sheet, before, |r| users.contains(&r.symbol));
    }
    Ok(json!({"id": id}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    #[test]
    fn the_wizard_makes_and_changes_parts() {
        let mut s = Session::new(Project::default());
        s.execute("project.new", &json!({})).unwrap();
        let mut v = json!({"package": "soic", "pins": 8, "pitch": 1.27, "body_width": "3.8-4.0", "body_length": 4.9,
            "height": 1.75, "lead_span": "5.8-6.2", "lead_length": "0.4-1.27", "lead_width": [0.31, 0.51]});
        let before = s.revision();
        let r = s.execute("library.footprint_wizard", &v).unwrap();
        assert_eq!(
            (r["pad_count"].as_u64(), &r["assumed"]),
            (Some(8), &json!([]))
        );
        assert_eq!(
            r["pads_mm"]["rows"][0],
            json!(["1", -2.4734, -1.905, 1.97, 0.6])
        );
        assert_eq!(s.revision(), before, "nothing was named, nothing changes");
        assert_eq!(r["findings"], json!([]));
        // An exposed pad on top of the others is a finding before the part is stored too.
        let mut wide = v.clone();
        wide["exposed_pad"] = json!([4.4, 4.4]);
        let look = s.execute("library.footprint_wizard", &wide).unwrap();
        wide["name"] = json!("WIDE");
        let kept = s.execute("library.footprint_wizard", &wide).unwrap();
        assert_eq!(look["findings"], kept["findings"]);
        v["name"] = json!("AMP");
        let r = s.execute("library.footprint_wizard", &v).unwrap();
        assert_eq!(r["findings"], json!([]));
        v.as_object_mut().unwrap().remove("name");
        v["part"] = json!("AMP");
        v["density"] = json!("A");
        s.execute("library.footprint_wizard", &v).unwrap();
        let part = s
            .project()
            .parts
            .values()
            .find(|x| x.name == "AMP")
            .unwrap();
        assert_eq!(
            (
                part.pins.len(),
                part.fields["footprint"].ends_with("_LevelA")
            ),
            (8, true)
        );
        let r = s.execute("library.check", &json!({"part": "AMP"})).unwrap();
        assert_eq!(r["findings"], json!([]));
        v["part"] = json!("NOPE");
        assert_eq!(
            s.execute("library.footprint_wizard", &v)
                .unwrap_err()
                .field
                .unwrap(),
            "part"
        );
        for (key, bad) in [
            ("package", json!("sop")),
            ("rows", json!(2)),
            ("pitch", json!("x")),
            ("lead", json!(1)),
        ] {
            let mut v = json!({"package": "soic"});
            v[key] = bad;
            assert!(s.execute("library.footprint_wizard", &v).is_err(), "{key}");
        }
    }
    #[test]
    fn only_the_allowed_folders_are_written() {
        let mut s = Session::new(Project::default());
        let access = Access {
            roots: Some(vec![]),
            ..Default::default()
        };
        let e = s
            .execute_with("library.create", &json!({"library": "X"}), &access)
            .unwrap_err();
        assert_eq!(e.code, "outside_allowed");
    }
}
