//! Design variants, and the parts list that shows the design with the active one applied.
use crate::run::{Res, bad, missing, params, parse, sheet_of};
use crate::{Access, CommandSpec, Effect};
use cc_model::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

params! {
    Set { id: Option<VariantId>, name: String }
    Id { id: VariantId }
    Activate { id: Option<VariantId> }
    Assign { id: VariantId, symbols: Vec<SymbolId>, fitted: Option<bool>, #[serde(default)] fields: BTreeMap<String, Option<String>> }
    List { }
    Parts { #[serde(default)] group: bool }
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
        "variant.set",
        "Add or rename variant",
        "copy",
        Edit,
        r#"{"type":"object","description":"A variant is another assembly of the same board. Without an id a new one is added","properties":{"id":{"type":"string"},"name":{"type":"string"}},"required":["name"],"additionalProperties":false}"#
    ),
    command!(
        "variant.delete",
        "Delete variant",
        "delete",
        Edit,
        r#"{"type":"object","properties":{"id":{"type":"string"}},"required":["id"],"additionalProperties":false}"#
    ),
    command!(
        "variant.activate",
        "Activate variant",
        "check",
        Edit,
        r#"{"type":"object","description":"Outputs and simulation use the active variant; null is the base design. Commands that set fields keep changing the base design","properties":{"id":{"type":["string","null"]}},"required":["id"],"additionalProperties":false}"#
    ),
    command!(
        "variant.assign",
        "Change parts in variant",
        "component",
        Edit,
        r#"{"type":"object","properties":{"id":{"type":"string"},"symbols":{"type":"array","minItems":1,"items":{"type":"string"}},"fitted":{"type":"boolean","description":"A part that is not fitted is also left out of the simulation"},"fields":{"type":"object","description":"Value, part number or any other field; an empty text removes the field in this variant, null goes back to the base design","additionalProperties":{"type":["string","null"]}}},"required":["id","symbols"],"additionalProperties":false}"#
    ),
    command!(
        "variant.list",
        "List variants",
        "copy",
        Read,
        r#"{"type":"object","properties":{},"additionalProperties":false}"#
    ),
    command!(
        "schematic.parts",
        "List parts",
        "bom",
        Read,
        r#"{"type":"object","description":"The rows of the BOM with the ids of their symbols, as the active variant has them","properties":{"group":{"type":"boolean","description":"Equal parts share a row; default: one row per symbol"}},"additionalProperties":false}"#
    ),
];
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, _access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "variant.set" => parse(v).and_then(|q| set(next, q)),
        "variant.delete" => parse::<Id>(v).and_then(|q| {
            variant(next, q.id)?;
            let p = Arc::make_mut(next);
            p.variants.remove(&q.id);
            p.active_variant = p.active_variant.filter(|a| *a != q.id);
            Ok(json!({}))
        }),
        "variant.activate" => parse::<Activate>(v).and_then(|q| {
            if let Some(id) = q.id {
                variant(next, id)?;
            }
            Arc::make_mut(next).active_variant = q.id;
            Ok(json!({}))
        }),
        "variant.assign" => parse(v).and_then(|q| assign(next, q)),
        "variant.list" => parse::<List>(v).map(|_| list(next)),
        "schematic.parts" => parse::<Parts>(v).map(|q| parts(next, q.group)),
        _ => return None,
    })
}
/// The design an output or simulation command works on; `None` if that is the project as it is.
pub fn output(id: &str, p: &Project) -> Option<Arc<Project>> {
    let sim = id.starts_with("sim.");
    // A job has a variant of its own.
    if !sim && (!id.starts_with("export.") || id == "export.job") {
        return None;
    }
    // Without changes left it is applied already, or it never had any.
    let v = p.active_variant.and_then(|id| p.variants.get(&id));
    let v = v.filter(|v| !v.not_fitted.is_empty() || !v.fields.is_empty());
    let vias = p.classes.values().any(|c| !c.vias.is_default());
    if v.is_none() && !p.has_channels() && !vias {
        return None;
    }
    let mut out = p.resolved().into_owned();
    let Some(v) = v else {
        return Some(Arc::new(out));
    };
    // The name stays, the outputs print it.
    if let Some(done) = p.active_variant.and_then(|id| out.variants.get_mut(&id)) {
        done.not_fitted.clear();
        done.fields.clear();
    }
    // `dnp` of the base design stays in the simulation: that is how test sources are kept off the board.
    if sim {
        for s in out.sheets.values_mut() {
            s.symbols.retain(|k, _| !v.not_fitted.contains(k));
        }
    }
    Some(Arc::new(out))
}
fn variant(p: &Project, id: VariantId) -> Res<&Variant> {
    p.variants.get(&id).ok_or_else(|| missing("variant"))
}
fn set(next: &mut Arc<Project>, q: Set) -> Res<Value> {
    if let Some(id) = q.id {
        variant(next, id)?;
    }
    // The default id is 0, not a new one.
    let id = match q.id {
        Some(id) => id,
        None => VariantId::new(),
    };
    let mut others = next.variants.iter().filter(|(k, _)| **k != id);
    let taken = others.any(|(_, v)| v.name.to_lowercase() == q.name.trim().to_lowercase());
    let name = q.name.trim();
    if name.is_empty() || taken {
        return Err(bad(
            "name",
            "A variant needs a name that no other variant has",
        ));
    }
    let p = Arc::make_mut(next);
    p.variants.entry(id).or_default().name = name.into();
    Ok(json!({ "id": id }))
}
pub(crate) fn may_differ<'a>(what: &str, keys: impl Iterator<Item = &'a String>) -> Res<()> {
    for k in keys {
        if k.trim().is_empty()
            || ["dnp", "designator", "footprint"].contains(&k.to_lowercase().as_str())
        {
            return Err(bad(
                "fields",
                format!("\"{k}\" cannot differ in {what}; use fitted to leave a part out"),
            ));
        }
    }
    Ok(())
}
fn assign(next: &mut Arc<Project>, mut q: Assign) -> Res<Value> {
    q.fields = crate::edit_ops::known_keys(q.fields);
    variant(next, q.id)?;
    if q.symbols.is_empty() {
        return Err(bad("symbols", "Give at least one symbol"));
    }
    if q.fitted.is_none() && q.fields.is_empty() {
        return Err(bad("fields", "Give fitted or at least one field"));
    }
    may_differ("a variant", q.fields.keys())?;
    let mut absent = BTreeMap::new();
    // Each channel can differ, so these are the symbols of the channels.
    let flat = next.expanded().into_owned();
    for id in &q.symbols {
        sheet_of(&flat, *id)?;
    }
    for id in &crate::run::whole(&flat, q.symbols.iter().copied()) {
        let s = &flat.sheets[&sheet_of(&flat, *id)?].symbols[id];
        // "MPN" changes the field that the design calls "Part number".
        let part = next.parts.get(&s.part).map(|x| &x.fields);
        let names: Vec<String> = [Some(&s.fields), part]
            .into_iter()
            .flatten()
            .flat_map(|f| f.keys().cloned())
            .collect();
        absent.insert(*id, (s.fields.contains_key("dnp"), names));
    }
    let v = Arc::make_mut(next).variants.get_mut(&q.id);
    let v = v.ok_or_else(|| missing("variant"))?;
    for (id, (absent, names)) in absent {
        let fields = v.fields.entry(id).or_default();
        for (k, x) in &q.fields {
            let own = names.iter().find(|n| cc_fab::same_field(n, k));
            let k = own.unwrap_or(k);
            match x {
                Some(x) => fields.insert(k.clone(), x.clone()),
                None => fields.remove(k),
            };
        }
        if let Some(fitted) = q.fitted {
            fields.remove("dnp");
            v.not_fitted.remove(&id);
            if !fitted {
                v.not_fitted.insert(id);
            } else if absent {
                // The base design leaves it out, this variant does not.
                fields.insert("dnp".into(), String::new());
            }
        }
        if fields.is_empty() {
            v.fields.remove(&id);
        }
    }
    Ok(json!({}))
}
fn list(p: &Project) -> Value {
    let p = &*p.expanded();
    let leads = p.leads();
    let symbols = || {
        let all = p.sheets.values().flat_map(|s| &s.symbols);
        all.filter(|x| leads.get(x.0) == Some(x.0))
    };
    let variants: Vec<Value> = p
        .variants
        .iter()
        .map(|(id, v)| {
            let changes: Vec<Value> = symbols()
                .filter(|(k, _)| v.not_fitted.contains(k) || v.fields.contains_key(k))
                .map(|(k, s)| {
                    let mut fields = v.fields.get(k).cloned().unwrap_or_default();
                    let absent = v.not_fitted.contains(k);
                    let refit = fields.remove("dnp").is_some();
                    let mut out = json!({"id": k, "designator": s.designator, "fields": fields});
                    if refit || absent {
                        out["fitted"] = (!absent).into();
                    }
                    out
                })
                .collect();
            json!({"id": id, "name": v.name, "changes": changes})
        })
        .collect();
    json!({"active": p.active_variant, "variants": variants})
}
/// The BOM of `cc-fab`, asked in a way that says which symbols a line stands for.
fn parts(p: &Project, group: bool) -> Value {
    const ROW: &str = "circuitcraft row";
    let head = |s: &Symbol| {
        let d = s.designator.trim_end_matches(|c: char| c.is_ascii_digit());
        d.to_owned()
    };
    let shown = p.resolved();
    let leads = shown.leads();
    let symbols = shown.sheets.values().flat_map(|s| &s.symbols);
    // A component has one row, which stands for the units it has.
    let symbols = symbols.filter(|x| leads.get(x.0) == Some(x.0));
    let mut all: Vec<(String, u64, &str, SymbolId)> = symbols
        .map(|(id, s)| {
            let head = head(s);
            let number = s.designator[head.len()..].parse().unwrap_or(0);
            (head, number, s.designator.as_str(), *id)
        })
        .collect();
    all.sort_unstable();
    let row_of: BTreeMap<SymbolId, usize> = all.iter().enumerate().map(|(i, x)| (x.3, i)).collect();
    // Designators may be missing or doubled, so every symbol gets one of its own that ends in its row.
    let mut bare = Project {
        sheets: shown.sheets.clone(),
        parts: shown.parts.clone(),
        ..Default::default()
    };
    for s in bare.sheets.values_mut() {
        s.symbols.retain(|id, _| row_of.contains_key(id));
    }
    for (id, s) in bare.sheets.values_mut().flat_map(|s| &mut s.symbols) {
        // It is alone now.
        s.unit = 0;
        let row = row_of.get(id).copied().unwrap_or_default();
        s.designator = format!("{}{row}", head(s));
        if !group {
            s.fields.insert(ROW.into(), row.to_string());
        }
    }
    let by: &[String] = if group { &[] } else { &[ROW.into()] };
    // Without a single part there is no field to group by.
    let Ok(bom) = cc_fab::bom(&bare, by) else {
        return json!({"columns": [], "rows": []});
    };
    let pick = |v: &[String]| -> Vec<String> {
        let kept = bom
            .columns
            .iter()
            .zip(v)
            .filter(|(c, _)| !c.eq_ignore_ascii_case(ROW));
        kept.map(|(_, x)| x.clone()).collect()
    };
    let rows: Vec<Value> = bom
        .lines
        .iter()
        .map(|l| {
            let of = |d: &String| {
                let head = d.trim_end_matches(|c: char| c.is_ascii_digit());
                all.get(d[head.len()..].parse::<usize>().ok()?)
            };
            let own: Vec<_> = l.designators.iter().filter_map(of).collect();
            let ids: Vec<SymbolId> = own.iter().flat_map(|x| shown.component(x.3)).collect();
            let names: Vec<&str> = own.iter().map(|x| x.2).collect();
            json!({"symbols": ids, "designators": names, "cells": pick(&l.cells), "fitted": l.fitted})
        })
        .collect();
    json!({"columns": pick(&bom.columns), "rows": rows})
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use cc_model::*;
    use serde_json::{Value, json};

    fn ok(s: &mut Session, id: &str, v: Value) -> Value {
        s.execute(id, &v).unwrap_or_else(|e| panic!("{id}: {e:?}"))
    }
    fn symbol(s: &Session, name: &str) -> SymbolId {
        let p = s.project();
        let mut all = p.sheets.values().flat_map(|x| &x.symbols);
        *all.find(|x| x.1.designator == name).unwrap().0
    }
    fn deck(s: &mut Session) -> String {
        let v = ok(s, "sim.deck", json!({}));
        v["deck"].as_str().unwrap().into()
    }
    fn bom(s: &mut Session) -> String {
        let v = ok(s, "export.bom", json!({}));
        v["csv"].as_str().unwrap().into()
    }
    #[test]
    fn a_variant_reaches_outputs_and_simulation_but_not_the_design() {
        let mut s = Session::new(samples::divider());
        let (r1, r2) = (symbol(&s, "R1"), symbol(&s, "R2"));
        let base = (bom(&mut s), deck(&mut s));
        let id = ok(&mut s, "variant.set", json!({"name": " Lite "}))["id"].clone();
        let all = json!({"id": id, "symbols": [r1], "fields": {"value": "123k", "MPN": "X-1"}});
        ok(&mut s, "variant.assign", all);
        let absent = json!({"id": id, "symbols": [r2], "fitted": false});
        ok(&mut s, "variant.assign", absent);
        assert_eq!((bom(&mut s), deck(&mut s)), base, "not active yet");

        ok(&mut s, "variant.activate", json!({"id": id}));
        let before = s.project().clone();
        let (list, sim) = (bom(&mut s), deck(&mut s));
        assert!(list.contains("123k") && list.contains("X-1") && list.contains(",no"));
        assert!(!base.0.contains(",no"));
        assert!(sim.contains("123k") && !sim.lines().any(|l| l.starts_with("R2 ")));
        assert!(base.1.lines().any(|l| l.starts_with("R2 ")), "{}", base.1);
        assert!(std::sync::Arc::ptr_eq(&before, s.project()));
        // Fields set the usual way are those of the base design.
        let q = json!({"ids": [r1], "fields": {"value": "7k"}});
        ok(&mut s, "schematic.set_fields", q);
        assert!(bom(&mut s).contains("123k"));
        let own = &s.project().sheets[&s.project().root].symbols[&r1].fields;
        assert_eq!(
            (own["value"].as_str(), own.contains_key("MPN")),
            ("7k", false)
        );

        let list = ok(&mut s, "variant.list", json!({}));
        assert_eq!(
            (&list["active"], &list["variants"][0]["name"]),
            (&id, &json!("Lite"))
        );
        assert_eq!(list["variants"][0]["changes"].as_array().unwrap().len(), 2);
        // Null and "fitted" take the changes back.
        let undo = json!({"id": id, "symbols": [r1, r2], "fitted": true, "fields": {"value": null, "MPN": null}});
        ok(&mut s, "variant.assign", undo);
        assert_eq!(bom(&mut s), {
            ok(&mut s, "variant.activate", json!({"id": null}));
            bom(&mut s)
        });
        ok(&mut s, "variant.activate", json!({"id": id}));
        ok(&mut s, "variant.delete", json!({"id": id}));
        assert!(s.project().active_variant.is_none() && s.project().variants.is_empty());
        ok(&mut s, "edit.undo", json!({}));
        assert!(s.project().active_variant.is_some());
    }
    #[test]
    fn a_variant_can_fit_what_the_base_design_leaves_out() {
        let mut s = Session::new(samples::divider());
        let r1 = symbol(&s, "R1");
        let q = json!({"ids": [r1], "fields": {"dnp": "yes"}});
        ok(&mut s, "schematic.set_fields", q);
        assert!(bom(&mut s).contains(",no"));
        let id = ok(&mut s, "variant.set", json!({"name": "Full"}))["id"].clone();
        ok(
            &mut s,
            "variant.assign",
            json!({"id": id, "symbols": [r1], "fitted": true}),
        );
        ok(&mut s, "variant.activate", json!({"id": id}));
        assert!(!bom(&mut s).contains(",no"));
        let list = ok(&mut s, "variant.list", json!({}));
        assert_eq!(list["variants"][0]["changes"][0]["fitted"], true);
    }
    #[test]
    fn a_variant_buys_the_part_number_it_names() {
        for (base, variant) in [
            ("Part number", "MPN"),
            ("MPN", "mpn"),
            ("Manufacturer", "MFR"),
        ] {
            let mut s = Session::new(samples::divider());
            let r1 = symbol(&s, "R1");
            ok(
                &mut s,
                "schematic.set_fields",
                json!({"ids": [r1], "fields": {base: "OLD"}}),
            );
            let id = ok(&mut s, "variant.set", json!({"name": "A"}))["id"].clone();
            let q = json!({"id": id, "symbols": [r1], "fields": {variant: "NEW"}});
            ok(&mut s, "variant.assign", q);
            ok(&mut s, "variant.activate", json!({"id": id}));
            let list = bom(&mut s);
            assert!(
                list.contains("NEW") && !list.contains("OLD"),
                "{base} {variant}: {list}"
            );
            let q = json!({"id": id, "symbols": [r1], "fields": {"Footprint": "1206"}});
            assert!(s.execute("variant.assign", &q).is_err());
        }
    }
    #[test]
    fn wrong_calls_change_nothing() {
        let mut s = Session::new(samples::divider());
        let r1 = symbol(&s, "R1");
        let id = ok(&mut s, "variant.set", json!({"name": "A"}))["id"].clone();
        let other = ok(&mut s, "variant.set", json!({"name": "B2"}))["id"].clone();
        assert_ne!(id, other);
        let before = s.project().clone();
        for (command, q) in [
            ("variant.set", json!({"name": "a"})),
            ("variant.set", json!({"name": " "})),
            ("variant.set", json!({"id": "77", "name": "B"})),
            ("variant.delete", json!({"id": "77"})),
            ("variant.activate", json!({"id": "77"})),
            ("variant.assign", json!({"id": id, "symbols": [r1]})),
            (
                "variant.assign",
                json!({"id": id, "symbols": [], "fitted": false}),
            ),
            (
                "variant.assign",
                json!({"id": id, "symbols": ["77"], "fitted": false}),
            ),
            (
                "variant.assign",
                json!({"id": id, "symbols": [r1], "fields": {"designator": "R9"}}),
            ),
        ] {
            assert!(s.execute(command, &q).is_err(), "{command} {q}");
        }
        assert!(std::sync::Arc::ptr_eq(&before, s.project()));
        ok(&mut s, "variant.set", json!({"id": id, "name": "a"}));
    }
    #[test]
    fn the_parts_list_names_the_symbols_of_every_row() {
        let mut s = Session::new(samples::divider());
        let (r1, r2) = (symbol(&s, "R1"), symbol(&s, "R2"));
        // Doubled designators still give a row for each symbol.
        let mut p = (**s.project()).clone();
        let root = p.root;
        p.sheets
            .get_mut(&root)
            .unwrap()
            .symbols
            .get_mut(&r2)
            .unwrap()
            .designator = "R1".into();
        s = Session::new(p);
        let q = json!({"ids": [r1, r2], "fields": {"value": "1k", "Rating": "50 V"}});
        ok(&mut s, "schematic.set_fields", q);
        let row = |v: &Value, id: SymbolId| {
            let rows = v["rows"].as_array().unwrap().clone();
            let own = |r: &&Value| r["symbols"].as_array().unwrap().contains(&json!(id));
            rows.iter().find(own).unwrap().clone()
        };
        let one = ok(&mut s, "schematic.parts", json!({}));
        assert_eq!(row(&one, r1)["symbols"], json!([r1]));
        assert_eq!(row(&one, r2)["designators"], json!(["R1"]));
        let columns = one["columns"].as_array().unwrap();
        assert!(
            columns.contains(&json!("Rating"))
                && !one.to_string().to_lowercase().contains("circuitcraft")
        );
        assert_eq!(
            row(&one, r2)["cells"].as_array().unwrap().len(),
            columns.len()
        );
        let many = ok(&mut s, "schematic.parts", json!({"group": true}));
        assert_eq!(row(&many, r1)["symbols"].as_array().unwrap().len(), 2);
        ok(&mut s, "project.new", json!({}));
        assert_eq!(ok(&mut s, "schematic.parts", json!({}))["rows"], json!([]));
    }
}
