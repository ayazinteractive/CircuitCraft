//! Electrical rule check.
use crate::{Net, finding, hidden_net, is_ground, is_port, pin_at};
use cc_model::*;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// The pin type matrix. Nets with one pin are reported as floating instead.
/// `lead`: the symbol that stands for the component.
fn pin_types(p: &Project, lead: &dyn Fn(&SymbolId) -> SymbolId, net: &Net, out: &mut Vec<Finding>) {
    use PinKind::*;
    let pins: Vec<(SheetId, SymbolId, &Symbol, Cow<Part>, Pin)> = net
        .pins
        .iter()
        .filter_map(|(sid, r)| {
            let s = p.sheets.get(sid)?.symbols.get(&r.symbol)?;
            let part = p.shown_part(s)?;
            let pin = part.pins.iter().find(|x| x.number == r.pin)?.clone();
            Some((*sid, r.symbol, s, part, pin))
        })
        .collect();
    if pins.len() < 2 {
        return;
    }
    let mut report = |code: &str, severity, why: &str, wanted: &dyn Fn(PinKind) -> bool| {
        let hit: Vec<_> = pins
            .iter()
            .filter(|(sid, _, s, part, pin)| {
                wanted(pin.kind)
                    && !is_port(part)
                    && !p
                        .sheets
                        .get(sid)
                        .is_some_and(|x| x.no_connects.contains(&pin_at(s, pin)))
            })
            .collect();
        let Some((_, _, s, _, pin)) = hit.first() else {
            return;
        };
        let names: BTreeSet<_> = hit
            .iter()
            .map(|(_, _, s, _, pin)| format!("{}.{}", s.designator, pin.number))
            .collect();
        let names: Vec<_> = names.into_iter().collect();
        let mut subjects: Vec<_> = hit.iter().map(|h| Item::Symbol(h.0, h.1)).collect();
        subjects.dedup();
        subjects.push(Item::Net(net.name.clone()));
        out.push(finding(
            code,
            severity,
            format!("Net {}: {why}: {}", net.name.0, names.join(", ")),
            Some(pin_at(s, pin)),
            subjects,
        ));
    };
    let drives = |k: PinKind| matches!(k, Output | PowerOut);
    // Doubled pins of one part, such as two OUT pins of a regulator, are one output.
    let outputs: BTreeSet<_> = pins
        .iter()
        .filter(|x| drives(x.4.kind) && !is_port(&x.3))
        .map(|x| (lead(&x.1), &x.4.name))
        .collect();
    if outputs.len() > 1 {
        report(
            "output-conflict",
            Severity::Error,
            "outputs drive each other",
            &drives,
        );
    }
    let driven = pins
        .iter()
        .any(|x| is_port(&x.3) || !matches!(x.4.kind, Input | PowerIn | NoConnect));
    if !driven {
        report(
            "undriven-input",
            Severity::Warning,
            "nothing drives",
            &|k| k == Input,
        );
    }
    // A power symbol is only a name. Passive parts may carry the supply (connector, source, series diode);
    // a capacitor cannot.
    let powered = pins.iter().any(|(_, _, _, part, pin)| {
        let capacitor = part
            .spice
            .as_ref()
            .map_or(part.prefix == "C", |m| m.element.eq_ignore_ascii_case(&'C'));
        is_ground(part)
            || matches!(pin.kind, Output | PowerOut | Bidirectional)
            || (pin.kind == Passive && !capacitor)
    });
    if !powered && !net.is_ground {
        report(
            "unpowered-pin",
            Severity::Warning,
            "no power source for",
            &|k| k == PowerIn,
        );
    }
}

/// What the units of one component must have in common, and which of them are missing.
fn units(p: &Project, out: &mut Vec<Finding>) {
    type Placed<'a> = (SheetId, SymbolId, &'a Symbol);
    let mut all: BTreeMap<(PartId, &str), Vec<Placed>> = BTreeMap::new();
    for (&sid, sheet) in &p.sheets {
        for (&id, s) in &sheet.symbols {
            if let Some(g) = s.group() {
                all.entry(g).or_default().push((sid, id, s));
            }
        }
    }
    for ((part, name), mut own) in all {
        let Some(part) = p.parts.get(&part) else {
            continue;
        };
        own.sort_by_key(|x| (x.2.unit, x.1));
        let items =
            |v: &[Placed]| -> Vec<Item> { v.iter().map(|x| Item::Symbol(x.0, x.1)).collect() };
        let at = own.first().map(|x| x.2.at);
        for n in 1..=part.unit_count() {
            if !own.iter().any(|x| x.2.unit == n) {
                let message = format!("{name} unit {} is not placed", part.unit_title(n));
                let code = "unit-missing";
                out.push(finding(code, Severity::Warning, message, at, items(&own)));
            }
        }
        for same in own.chunk_by(|a, b| a.2.unit == b.2.unit) {
            let unit = same[0].2;
            let message = if unit.unit > part.unit_count() {
                format!("{}: {} has no such unit", unit.label(), part.name)
            } else if same.len() > 1 {
                format!("{} is placed {} times", unit.label(), same.len())
            } else {
                continue;
            };
            let code = "unit-duplicate";
            out.push(finding(
                code,
                Severity::Error,
                message,
                Some(unit.at),
                items(same),
            ));
        }
        let first = own[0].2;
        let mut differ: BTreeSet<&str> = BTreeSet::new();
        for (_, _, s) in &own {
            let keys = s.fields.keys().chain(first.fields.keys());
            differ.extend(
                keys.filter(|k| s.fields.get(*k) != first.fields.get(*k))
                    .map(|k| &**k),
            );
            if s.spice_override != first.spice_override {
                differ.insert("simulation model");
            }
        }
        if !differ.is_empty() {
            let differ: Vec<_> = differ.into_iter().collect();
            let message = format!("The units of {name} differ in: {}", differ.join(", "));
            let code = "unit-mismatch";
            out.push(finding(code, Severity::Warning, message, at, items(&own)));
        }
    }
}

pub fn erc(p: &Project) -> Vec<Finding> {
    crate::at_the_drawing(p, flat_erc(&p.expanded()))
}
fn flat_erc(p: &Project) -> Vec<Finding> {
    let (nets, mut out) = crate::flat_nets(p);
    let leads = p.leads();
    let lead = |id: &SymbolId| leads.get(id).copied().unwrap_or(*id);
    if p.sheets.values().any(|s| !s.symbols.is_empty()) && !nets.iter().any(|n| n.is_ground) {
        out.push(finding(
            "no-ground",
            Severity::Error,
            "Schematic has no ground; add a GND symbol".into(),
            None,
            vec![],
        ));
    }
    for net in &nets {
        // A pin that is on several units is still one pin.
        let [(sid, r), rest @ ..] = net.pins.as_slice() else {
            continue;
        };
        let same = |x: &(SheetId, PinRef)| x.1.pin == r.pin && lead(&x.1.symbol) == lead(&r.symbol);
        if !rest.iter().all(same) {
            continue;
        }
        let Some(sheet) = p.sheets.get(sid) else {
            continue;
        };
        let Some(s) = sheet.symbols.get(&r.symbol) else {
            continue;
        };
        let part = p.shown_part(s);
        let Some(pin) = part
            .as_ref()
            .and_then(|q| q.pins.iter().find(|x| x.number == r.pin))
        else {
            continue;
        };
        let at = pin_at(s, pin);
        if pin.kind == PinKind::NoConnect || sheet.no_connects.contains(&at) {
            continue;
        }
        let (code, msg) = if net.wires.is_empty() {
            ("floating-pin", "is not connected")
        } else {
            ("single-pin-net", "is the only pin on its net")
        };
        out.push(finding(
            code,
            Severity::Warning,
            format!("{}.{} {msg}", s.designator, r.pin),
            Some(at),
            vec![Item::Symbol(*sid, r.symbol), Item::Net(net.name.clone())],
        ));
    }
    for net in &nets {
        pin_types(p, &lead, net, &mut out);
    }
    units(p, &mut out);
    let placed: HashSet<_> = p.symbols().map(|x| (x.1.group(), x.1.unit)).collect();
    let mut seen: BTreeMap<&str, Vec<(Item, Pt)>> = BTreeMap::new();
    for (&sid, sheet) in &p.sheets {
        for (&id, s) in &sheet.symbols {
            let Some(part) = p.parts.get(&s.part) else {
                continue;
            };
            if is_port(part) {
                continue;
            }
            if lead(&id) != id {
                continue;
            }
            seen.entry(&s.designator)
                .or_default()
                .push((Item::Symbol(sid, id), s.at));
            let mut hidden: Vec<String> = Vec::new();
            for pin in part.pins.iter().filter(|x| hidden_net(part, x).is_some()) {
                if s.unit > 0 && pin.unit > 0 && !placed.contains(&(s.group(), pin.unit)) {
                    continue;
                }
                hidden.push(format!("{} ({})", pin.number, pin.name));
            }
            if !hidden.is_empty() {
                out.push(finding(
                    "hidden-power",
                    Severity::Info,
                    format!(
                        "{}: hidden supply pins are on the nets of their names: {}",
                        s.designator,
                        hidden.join(", ")
                    ),
                    Some(s.at),
                    vec![Item::Symbol(sid, id)],
                ));
            }
            let needs = s.spice_override.is_none()
                && part.spice.as_ref().is_some_and(|m| {
                    m.card.is_none() && "RCLVI".contains(m.element.to_ascii_uppercase())
                });
            let value = s.fields.get("value").or(part.fields.get("value"));
            if needs && value.is_none_or(|v| v.trim().is_empty()) {
                out.push(finding(
                    "missing-value",
                    Severity::Error,
                    format!("{}: value is missing", s.designator),
                    Some(s.at),
                    vec![Item::Symbol(sid, id)],
                ));
            }
        }
    }
    for (name, items) in seen.into_iter().filter(|(_, v)| v.len() > 1) {
        let unit = |i: &Item| match i {
            Item::Symbol(k, id) => p.sheets[k].symbols[id].unit > 0,
            _ => false,
        };
        let message = if items.iter().any(|i| unit(&i.0)) {
            format!("{name} is used by different parts; units of one component need the same part")
        } else {
            format!("{name} is used {} times", items.len())
        };
        out.push(finding(
            "duplicate-designator",
            Severity::Error,
            message,
            items.first().map(|i| i.1),
            items.into_iter().map(|i| i.0).collect(),
        ));
    }
    out
}
