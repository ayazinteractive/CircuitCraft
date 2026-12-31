//! Electrical rule check.
use crate::{Net, extract, finding, is_ground, is_port, pin_at};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet};

/// The pin type matrix. Nets with one pin are reported as floating instead.
fn pin_types(p: &Project, net: &Net, out: &mut Vec<Finding>) {
    use PinKind::*;
    let pins: Vec<(SheetId, SymbolId, &Symbol, &Part, &Pin)> = net
        .pins
        .iter()
        .filter_map(|(sid, r)| {
            let s = p.sheets.get(sid)?.symbols.get(&r.symbol)?;
            let part = p.parts.get(&s.part)?;
            let pin = part.pins.iter().find(|x| x.number == r.pin)?;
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
        .filter(|x| drives(x.4.kind) && !is_port(x.3))
        .map(|x| (x.1, &x.4.name))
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
        .any(|x| is_port(x.3) || !matches!(x.4.kind, Input | PowerIn | NoConnect));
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

pub fn erc(p: &Project) -> Vec<Finding> {
    let (nets, mut out) = extract(p);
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
        let [(sid, r)] = net.pins.as_slice() else {
            continue;
        };
        let Some(sheet) = p.sheets.get(sid) else {
            continue;
        };
        let Some(s) = sheet.symbols.get(&r.symbol) else {
            continue;
        };
        let Some(pin) = p
            .parts
            .get(&s.part)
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
        pin_types(p, net, &mut out);
    }
    let mut seen: BTreeMap<&str, Vec<(Item, Pt)>> = BTreeMap::new();
    for (&sid, sheet) in &p.sheets {
        for (&id, s) in &sheet.symbols {
            let Some(part) = p.parts.get(&s.part) else {
                continue;
            };
            if is_port(part) {
                continue;
            }
            seen.entry(&s.designator)
                .or_default()
                .push((Item::Symbol(sid, id), s.at));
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
        out.push(finding(
            "duplicate-designator",
            Severity::Error,
            format!("{name} is used {} times", items.len()),
            items.first().map(|i| i.1),
            items.into_iter().map(|i| i.0).collect(),
        ));
    }
    out
}
