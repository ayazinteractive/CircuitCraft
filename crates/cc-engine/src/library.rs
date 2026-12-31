//! Parts stored in the project.
use crate::rules::free_name;
use crate::run::{MAX_POINT, Res, bad, err, failed, follow, missing, params, pins};
use cc_model::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

params! {
    PartSave { id: Option<PartId>, part: Part }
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
