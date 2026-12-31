//! What makes the program usable without seeing it: pictures, connecting pins by net name, and names in place of ids.
use crate::run::{GRID, Res, bad, board, failed, missing, on_wire, params, parse, pins};
use crate::{Access, CommandSpec, Effect};
use cc_model::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "schematic.net",
        label: "Connect pins to net",
        icon: "wire",
        shortcut: None,
        effect: Effect::Edit,
        input: r#"{"type":"object","description":"Connects pins by name: each gets a short wire with the net's label, or a ground symbol for GND. The quickest way to draw a netlist","properties":{"name":{"type":"string","minLength":1,"description":"Net name; GND or 0 is ground"},"pins":{"type":"array","minItems":1,"items":{"type":"string"},"description":"\"U1.3\" by number or \"U1.VCC\" by name; a name that several pins have connects them all"}},"required":["name","pins"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "schematic.swap",
        label: "Swap part",
        icon: "component",
        shortcut: None,
        effect: Effect::Edit,
        input: r#"{"type":"object","description":"Puts another part in place of a symbol: designator and place stay, the wires of the old pins go and the new pins are connected by net name. Then run board.update_from_schematic","properties":{"id":{"type":"string","description":"Symbol id or designator"},"part":{"type":"string","description":"As in schematic.place"},"value":{"type":"string"},"nets":{"type":"object","additionalProperties":{"type":"string"},"description":"Net for each new pin by number or name, such as {\"VO\": \"3V3\"}; a pin left out takes the net of the old pin with the same name"}},"required":["id","part"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "view.svg",
        label: "Picture of sheet or board",
        icon: "sheet",
        shortcut: None,
        effect: Effect::Read,
        input: r#"{"type":"object","description":"An SVG with a ruler in mm; over MCP the look tool returns it as an image","properties":{"what":{"enum":["schematic","board"]},"sheet":{"type":"string","description":"Default: the main sheet"},"layers":{"type":"array","items":{"type":"integer"},"description":"Board layers by id; default: copper and silkscreen of the side"},"back":{"type":"boolean","description":"The board from below"},"region":{"type":"array","description":"Two corners in nm","minItems":2,"maxItems":2,"items":{"type":"object","properties":{"x":{"type":"integer"},"y":{"type":"integer"}},"required":["x","y"],"additionalProperties":false}},"marks":{"type":"boolean","description":"Number the ERC or DRC findings in the picture; default true"}},"required":["what"],"additionalProperties":false}"#,
    },
];
/// Findings numbered in a picture at most.
const MARKS: usize = 30;

#[derive(Clone, Copy, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Schematic,
    Board,
}
params! {
    NetP { name: String, pins: Vec<String> }
    OpenP { pins: Vec<String> }
    SwapP { id: SymbolId, part: String, value: Option<String>, #[serde(default)] nets: BTreeMap<String, String> }
    ViewP { what: What, sheet: Option<SheetId>, layers: Option<Vec<LayerId>>, #[serde(default)] back: bool, region: Option<[Pt; 2]>, marks: Option<bool> }
}
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "schematic.net" => parse(v).and_then(|q| net(next, q)),
        "schematic.no_connect" if v.get("pins").is_some() => {
            parse(v).and_then(|q| stay_open(next, q))
        }
        "schematic.swap" => parse(v).and_then(|q| swap(next, q)),
        "view.svg" => parse(v).and_then(|q| view(next, q, access)),
        _ => return None,
    })
}

/// Pins called `name`, such as "U1.3" or "U1.GND", with the direction away from the body.
fn named(p: &Project, name: &str) -> Res<Vec<(SheetId, Pt, Pt)>> {
    let shape = || bad("pins", format!("{name}: a pin looks like U1.3 or U1.VCC"));
    // The designator is what exists: a pin name may hold a dot.
    let (des, pin) = name
        .match_indices('.')
        .map(|(i, _)| (&name[..i], &name[i + 1..]))
        .find(|x| p.symbols().any(|s| s.1.designator == x.0))
        .ok_or_else(|| match name.split_once('.') {
            Some((d, _)) => crate::channels::named_channel(p, d, "pins")
                .unwrap_or_else(|| bad("pins", format!("No symbol is called {d}"))),
            None => shape(),
        })?;
    let (mut by_number, mut by_name) = (Vec::new(), Vec::new());
    let mut has = Vec::new();
    for (sheet, s) in &p.sheets {
        for y in s.symbols.values().filter(|y| y.designator == des) {
            for n in p.shown_part(y).iter().flat_map(|x| &x.pins) {
                let to = |q: Pt| cc_geom::place(q, y.at, y.rot, y.mirror);
                let step = cc_geom::place(Pt::new(GRID, 0), Pt::default(), n.dir, false);
                let row = (*sheet, to(n.at), to(n.at + step) - to(n.at));
                if n.number == pin {
                    by_number.push(row);
                }
                if n.name.eq_ignore_ascii_case(pin) {
                    by_name.push(row);
                }
                has.push(format!("{} {}", n.number, n.name));
            }
        }
    }
    if by_number.is_empty() {
        by_number = by_name;
    }
    if by_number.is_empty() {
        has.truncate(100);
        let message = format!("{des} has no pin {pin}; it has: {}", has.join(", "));
        return Err(bad("pins", message));
    }
    Ok(by_number)
}
fn stay_open(next: &mut Arc<Project>, q: OpenP) -> Res<Value> {
    for pin in &q.pins {
        for (sheet, at, _) in named(next, pin)? {
            step(
                next,
                "schematic.no_connect",
                json!({"at": at, "sheet": sheet}),
            )?;
        }
    }
    Ok(json!({}))
}
fn net(next: &mut Arc<Project>, q: NetP) -> Res<Value> {
    let name = q.name.trim();
    if name.is_empty() || name.contains('/') {
        return Err(bad("name", "A net name is not empty and has no /"));
    }
    let ground = name == "0" || name.eq_ignore_ascii_case("gnd");
    let label = NetName(if ground { "0" } else { name }.into());
    let mut added = 0;
    // Pins on one spot, such as the grounds of a KiCad part, need one wire.
    let mut done: BTreeSet<(SheetId, Pt)> = BTreeSet::new();
    for pin in &q.pins {
        for (sheet, at, out) in named(next, pin)? {
            if !done.insert((sheet, at)) {
                continue;
            }
            let others = |p: &Project| -> Vec<Pt> {
                pins(p, sheet)
                    .into_iter()
                    .map(|x| x.1)
                    .filter(|x| *x != at)
                    .collect()
            };
            let s = next.sheets.get(&sheet).ok_or_else(|| missing("sheet"))?;
            let touching = s.wires.values().any(|w| on_wire(at, &w.path));
            if touching || others(next).contains(&at) {
                let uses = crate::channels::shown(next, sheet)?;
                let nets = cc_net::extract(next).0;
                let here = pins(next, sheet).into_iter().filter(|x| x.1 == at);
                let here: Vec<PinRef> = here.map(|x| x.0).collect();
                let of = |u: &Use| {
                    let own = |x: &(SheetId, PinRef)| {
                        let is = |r: &PinRef| u.symbol(r.symbol) == x.1.symbol && r.pin == x.1.pin;
                        x.0 == u.id && here.iter().any(is)
                    };
                    nets.iter().find(|n| n.pins.iter().any(own))
                };
                // The label counts, not the name the net has in the end: that may come from outside.
                let named = |u: &Use| {
                    of(u).is_some_and(|n| {
                        let labelled = |w: (&WireId, &Wire)| {
                            w.1.net_name.as_deref().map(str::trim) == Some(name)
                                && n.wires.contains(&(u.id, u.wire(*w.0)))
                        };
                        n.name == label || s.wires.iter().any(labelled)
                    })
                };
                if uses.iter().all(named) {
                    continue;
                }
                let own = uses.first().and_then(of);
                let on = own.map_or("another net", |n| n.name.0.as_str());
                let message = format!(
                    "{pin} is already connected to {on}; delete that wire first or use net.rename"
                );
                return Err(bad("pins", message));
            }
            let foreign = others(next);
            let ports = s.children.iter().flat_map(|c| c.ports.iter().map(|x| x.1));
            let foreign: Vec<Pt> = foreign.into_iter().chain(ports).collect();
            let free = |path: &[Pt; 2]| {
                !foreign.iter().any(|f| on_wire(*f, path))
                    && !s.wires.values().any(|w| {
                        path.iter().any(|e| on_wire(*e, &w.path))
                            || w.path.iter().any(|e| on_wire(*e, path))
                    })
            };
            let end = |n: i64| at + Pt::new(out.x.0 * n, out.y.0 * n);
            let path = [2, 1, 3, 4, 5, 6]
                .map(|n| [at, end(n)])
                .into_iter()
                .find(free);
            let path = path.ok_or_else(|| {
                bad(
                    "pins",
                    format!("There is no room for a wire at {pin}; move the symbols apart"),
                )
            })?;
            let end = path[1];
            let wire =
                json!({"path": path, "sheet": sheet, "net_name": if ground { "" } else { name }});
            step(next, "schematic.wire", wire)?;
            // It was to stay open; now it does not.
            if let Some(s) = Arc::make_mut(next).sheets.get_mut(&sheet) {
                s.no_connects.retain(|x| *x != at);
            }
            if ground {
                let part = json!({"part": "GND", "at": end, "sheet": sheet});
                step(next, "schematic.place", part)?;
            }
            added += 1;
        }
    }
    let nets = cc_net::extract(next).0;
    let mut on = nets.iter().find(|n| n.name == label);
    // A label on a sheet that is not the main one is only part of the name of its net.
    if on.is_none()
        && let Some((sheet, _)) = done.first()
    {
        let u = crate::channels::shown(next, *sheet)?.into_iter().next();
        let wires = next.sheets.get(sheet).map(|s| &s.wires);
        let mut own = wires.into_iter().flatten();
        let own = own.find(|w| w.1.net_name.as_deref().map(str::trim) == Some(name));
        if let (Some(u), Some((w, _))) = (u, own) {
            on = nets.iter().find(|n| n.wires.contains(&(u.id, u.wire(*w))));
        }
    }
    let count = on.map_or(0, |n| n.pins.len());
    Ok(json!({"net": label, "wires_added": added, "pins_on_net": count}))
}

/// The outcome of a command that is a step of another one.
fn step(next: &mut Arc<Project>, id: &str, v: Value) -> Res<Value> {
    crate::run::run(id, &v, next, 0, &Access::default())
}
fn swap(next: &mut Arc<Project>, q: SwapP) -> Res<Value> {
    let sheet = crate::run::sheet_of(next, q.id)?;
    let old = next.sheets[&sheet].symbols[&q.id].clone();
    if next.component(q.id).len() > 1 {
        return Err(bad(
            "id",
            format!(
                "{} has several units on the sheets; swap works for parts in one piece",
                old.designator
            ),
        ));
    }
    let part = next
        .parts
        .get(&old.part)
        .ok_or_else(|| missing("part"))?
        .clone();
    let all = cc_net::extract(next).0;
    // One channel stands for all: what is drawn on this sheet is the same in each.
    let uses = crate::channels::shown(next, sheet)?;
    let u = uses.first().ok_or_else(|| missing("sheet"))?;
    let me = u.symbol(q.id);
    if !all.iter().any(|n| n.pins.iter().any(|x| x.1.symbol == me)) && !part.pins.is_empty() {
        return Err(missing("nets of the symbol"));
    }
    let drawn = &next.sheets[&sheet];
    let mut taken: std::collections::HashSet<String> = (next.sheets.values())
        .flat_map(|s| s.wires.values())
        .filter_map(|w| Some(w.net_name.as_deref()?.trim().to_lowercase()))
        .collect();
    let mut label_of = |n: &cc_net::Net| -> String {
        let label = |(id, w): (&WireId, &Wire)| {
            let own = n.wires.contains(&(u.id, u.wire(*id)));
            w.net_name
                .as_deref()
                .filter(|_| own)
                .map(|n| n.trim().to_owned())
        };
        let power = drawn.symbols.values().any(|y| {
            let part = next.parts.get(&y.part);
            part.is_some_and(|x| x.prefix == "#PWR" && x.name == n.name.0)
        });
        let base = n.name.0.rsplit('/').next().unwrap_or("NET");
        match drawn.wires.iter().find_map(label) {
            Some(n) => n,
            None if n.is_ground || power => n.name.0.clone(),
            None => cc_net::unique_name(base, &mut taken),
        }
    };
    let mut names: Vec<(usize, String)> = Vec::new();
    // Nets that hold on to something else than this symbol, by the name of the pin.
    let mut nets: BTreeMap<String, String> = BTreeMap::new();
    for (i, n) in all.iter().enumerate() {
        let others = n.pins.iter().any(|x| x.1.symbol != me);
        let own = || n.pins.iter().filter(|x| x.1.symbol == me);
        if !others || own().next().is_none() {
            continue;
        }
        let label = label_of(n);
        names.push((i, label.clone()));
        for (_, r) in own() {
            let name = part
                .pins
                .iter()
                .find(|x| x.number == r.pin)
                .map(|x| x.name.to_lowercase());
            if let Some(name) = name.filter(|n| !["", "~"].contains(&n.as_str())) {
                nets.insert(name, label.clone());
            }
        }
    }
    // The stubs: wires from a pin of this symbol to a free end or to a ground symbol of their own.
    let own: Vec<Pt> = pins(next, sheet)
        .into_iter()
        .filter(|x| x.0.symbol == q.id)
        .map(|x| x.1)
        .collect();
    let s = &next.sheets[&sheet];
    let ports: Vec<Pt> = (s.children.iter())
        .flat_map(|c| c.ports.iter().map(|x| x.1))
        .collect();
    // What the old wires led to keeps the name of the net: a stub at the far end, a label on a wire that met them.
    let mut stubs: Vec<Wire> = Vec::new();
    let mut labels: Vec<(WireId, String)> = Vec::new();
    let mut gone = vec![Item::Symbol(sheet, q.id)];
    for (id, w) in &s.wires {
        let (Some(a), Some(b)) = (w.path.first(), w.path.last()) else {
            continue;
        };
        let ends = [own.contains(a), own.contains(b)];
        let net = all
            .iter()
            .position(|n| n.wires.contains(&(u.id, u.wire(*id))));
        let label = names.iter().find(|x| Some(x.0) == net).map(|x| x.1.clone());
        if let (true, Some(name)) = (ends.contains(&true), &label) {
            let meets = |o: &Wire| o.path.iter().any(|q| on_wire(*q, &w.path));
            let met = s.wires.iter().filter(|(k, o)| *k != id && meets(o));
            labels.extend(met.map(|x| (*x.0, name.clone())));
        }
        let far = match (own.contains(a), own.contains(b)) {
            (true, false) => *b,
            (false, true) => *a,
            (true, true) => {
                gone.push(Item::Wire(sheet, *id));
                continue;
            }
            _ => continue,
        };
        let busy = s
            .wires
            .iter()
            .any(|(k, o)| k != id && on_wire(far, &o.path));
        let there: Vec<PinRef> = pins(next, sheet)
            .into_iter()
            .filter(|x| x.1 == far)
            .map(|x| x.0)
            .collect();
        let grounds = there.iter().all(|r| {
            s.symbols
                .get(&r.symbol)
                .is_some_and(|y| y.designator.starts_with("#PWR"))
        });
        gone.push(Item::Wire(sheet, *id));
        let bare = !busy && grounds;
        if let (false, Some(name)) = (bare && !ports.contains(&far), label) {
            let mut path = w.path.clone();
            if far == *a {
                path.reverse();
            }
            // Up to one grid step, and never as far as the old pin.
            if let [.., from, to] = path[..] {
                let d = from - to;
                let long = d.x.0.abs().max(d.y.0.abs()).max(1);
                let part = GRID.min(long / 2);
                let step = |v: Nm| (i128::from(v.0) * i128::from(part) / i128::from(long)) as i64;
                stubs.push(Wire {
                    path: vec![to, to + Pt::new(step(d.x), step(d.y))],
                    from: None,
                    to: None,
                    net_name: Some(name),
                });
            }
        }
        if bare {
            gone.extend(there.into_iter().map(|r| Item::Symbol(sheet, r.symbol)));
        }
    }
    // Pins that lay on the old ones.
    let beside: Vec<(String, Pt)> = pins(next, sheet)
        .into_iter()
        .filter(|x| x.0.symbol != q.id && own.contains(&x.1))
        .filter_map(|(r, at)| {
            let r = (
                u.id,
                PinRef {
                    symbol: u.symbol(r.symbol),
                    pin: r.pin,
                },
            );
            let net = all.iter().position(|n| n.pins.contains(&r))?;
            Some((names.iter().find(|x| x.0 == net)?.1.clone(), at))
        })
        .collect();
    let lost: Vec<String> = crate::channels::own::own_values(next, q.id);
    step(next, "edit.delete", json!({"items": gone}))?;
    if let Some(s) = Arc::make_mut(next).sheets.get_mut(&sheet) {
        for (id, name) in labels {
            if let Some(w) = s.wires.get_mut(&id).filter(|w| w.net_name.is_none()) {
                w.net_name = Some(name);
            }
        }
        s.wires
            .extend(stubs.into_iter().map(|w| (WireId::new(), w)));
    }
    let place = json!({"part": q.part, "designator": old.designator, "at": old.at, "sheet": sheet, "rot": old.rot, "value": q.value});
    let mut out = step(next, "schematic.place", place)?;
    let p = &**next;
    let new = p
        .symbols()
        .find(|x| x.1.designator == old.designator)
        .and_then(|x| p.parts.get(&x.1.part));
    let new = new.ok_or_else(|| missing("part"))?.clone();
    for key in q.nets.keys() {
        if !new
            .pins
            .iter()
            .any(|n| n.number == *key || n.name.eq_ignore_ascii_case(key))
        {
            let has: Vec<String> = new
                .pins
                .iter()
                .take(100)
                .map(|n| format!("{} {}", n.number, n.name))
                .collect();
            return Err(bad(
                "nets",
                format!("{} has no pin {key}; it has: {}", new.name, has.join(", ")),
            ));
        }
    }
    let mut open = Vec::new();
    let mut joined: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for n in &new.pins {
        let given = q.nets.iter().find(|(k, _)| **k == n.number);
        let given = given.or_else(|| q.nets.iter().find(|(k, _)| k.eq_ignore_ascii_case(&n.name)));
        match given
            .map(|x| x.1)
            .or_else(|| nets.get(&n.name.to_lowercase()))
        {
            Some(net) => joined
                .entry(net.clone())
                .or_default()
                .push(format!("{}.{}", old.designator, n.number)),
            None => open.push(format!("{} {}", n.number, n.name)),
        }
    }
    for (name, pins) in &joined {
        step(next, "schematic.net", json!({"name": name, "pins": pins}))?;
    }
    for (name, at) in beside {
        let there = pins(next, sheet).into_iter().find(|x| x.1 == at);
        let y = there.and_then(|(r, _)| {
            let y = next.sheets[&sheet].symbols.get(&r.symbol)?;
            Some(format!("{}.{}", y.designator, r.pin))
        });
        step(next, "schematic.net", json!({"name": name, "pins": [y]}))?;
    }
    if !lost.is_empty() {
        out["own_values_lost"] = json!(lost);
    }
    out["nets"] = json!(joined);
    if !open.is_empty() {
        out["open_pins"] = json!(open);
    }
    Ok(out)
}

fn view(p: &Arc<Project>, q: ViewP, access: &Access) -> Res<Value> {
    if q.region.is_some_and(|[a, b]| a.x == b.x || a.y == b.y) {
        return Err(bad("region", "The two corners must differ in x and in y"));
    }
    let wanted = q.marks.unwrap_or(true);
    let mut notes: Vec<String> = Vec::new();
    let mut shot = cc_fab::Shot {
        region: q.region.map(|[a, b]| (a, b)),
        ..Default::default()
    };
    let mut findings = Vec::new();
    let svg = match q.what {
        What::Schematic => {
            let sheet = q.sheet.unwrap_or(p.root);
            if wanted {
                findings = cc_net::erc(p);
                // A finding says which sheet it is on only through what it is about.
                findings.retain(|f| {
                    f.subjects.iter().any(|x| match x {
                        Item::Symbol(s, _)
                        | Item::Wire(s, _)
                        | Item::Shape(s, _)
                        | Item::Sheet(s, _) => *s == sheet,
                        _ => false,
                    })
                });
            }
            let marks = marks(&mut findings, &mut shot, &mut notes);
            (cc_fab::sheet_svg(p, sheet, &shot), marks)
        }
        What::Board => {
            let b = board(p)?;
            let mut p = Project::clone(p);
            shot.open = cc_net::ratsnest(b)
                .into_iter()
                .map(|x| (x.1, x.2))
                .collect();
            if !shot.open.is_empty() {
                notes.push(format!(
                    "{} connections are not routed (magenta lines)",
                    shot.open.len()
                ));
            }
            if wanted {
                findings = cc_drc::Drc::new(&p).check(&access.cancel);
            }
            let marks = marks(&mut findings, &mut shot, &mut notes);
            let layers = q.layers.unwrap_or_else(|| {
                let copper = b.layers.iter().filter(|l| l.kind == LayerKind::Copper);
                copper
                    .map(|l| l.id)
                    .chain([if q.back { B_SILK } else { F_SILK }])
                    .collect()
            });
            for z in p.board.iter_mut().flat_map(|b| b.zones.values_mut()) {
                if z.filled_at.is_none() && !z.keepout && !z.fill.is_empty() {
                    z.fill.clear();
                    notes.push("A pour is out of date and not drawn; run pour.fill".into());
                }
            }
            (cc_fab::board_svg(&p, &layers, q.back, &shot), marks)
        }
    };
    notes.dedup();
    let (svg, marks) = svg;
    Ok(json!({"svg": svg.map_err(failed)?, "marks": marks, "notes": notes}))
}
/// Puts the findings that have a place into the picture and returns the text for each number.
fn marks(
    findings: &mut Vec<Finding>,
    shot: &mut cc_fab::Shot,
    notes: &mut Vec<String>,
) -> Vec<String> {
    let inside = |q: Pt| {
        shot.region.is_none_or(|(a, b)| {
            (a.x.min(b.x)..=a.x.max(b.x)).contains(&q.x)
                && (a.y.min(b.y)..=a.y.max(b.y)).contains(&q.y)
        })
    };
    findings.retain(|f| f.at.is_some_and(inside));
    if findings.len() > MARKS {
        notes.push(format!(
            "Only the first {MARKS} of {} findings are marked",
            findings.len()
        ));
    }
    findings.truncate(MARKS);
    shot.marks = findings.iter().filter_map(|f| f.at).collect();
    (1..)
        .zip(&*findings)
        .map(|(i, f)| format!("{i}: {}", f.message))
        .collect()
}

/// Ids are 32 hex digits. Anything else in their place is taken as a name: a designator for a symbol or a footprint, the
/// name of a sheet or a variant.
pub fn resolve(id: &str, v: &Value, p: &Project) -> Res<Option<Value>> {
    let is_name = |s: &str| s.len() != 32 || !s.bytes().all(|b| b.is_ascii_hexdigit());
    // A variant can differ from channel to channel, so it knows the parts by their names there.
    let flat = if ["variant.assign", "channel.assign"].contains(&id) {
        p.expanded()
    } else {
        std::borrow::Cow::Borrowed(p)
    };
    let symbol = |field: &str, d: &str, one: bool| -> Res<(SheetId, SymbolId)> {
        let p = &*flat;
        let mut own = p
            .sheets
            .iter()
            .flat_map(|(k, s)| s.symbols.iter().map(move |y| (*k, y)));
        let mut own = own.by_ref().filter(|(_, y)| y.1.designator == d);
        let first = own.next().ok_or_else(|| {
            let there = crate::channels::named_channel(p, d, field);
            there.unwrap_or_else(|| bad(field, format!("No symbol is called {d}")))
        })?;
        if one && own.next().is_some() {
            let message = format!("{d} has several units; use the id of one, from project.inspect");
            return Err(bad(field, message));
        }
        Ok((first.0, *first.1.0))
    };
    let footprint = |field: &str, d: &str| -> Res<FootprintId> {
        let all = p.board.iter().flat_map(|b| &b.footprints);
        let found = all.filter(|x| x.1.designator == d).map(|x| *x.0).next();
        found.ok_or_else(|| bad(field, format!("No footprint is called {d}; run board.update_from_schematic to add new parts to the board")))
    };
    // Ground is net 0; its symbol says GND.
    let own = p
        .board
        .iter()
        .flat_map(|b| b.footprints.values().flat_map(|f| f.nets.values()));
    let ground = !own.clone().any(|n| n.0 == "GND");
    let mut out = v.clone();
    let Some(o) = out.as_object_mut() else {
        return Ok(None);
    };
    let mut changed = false;
    for (key, value) in o.iter_mut() {
        let name = value.as_str().filter(|s| is_name(s)).map(str::to_owned);
        let new = match (key.as_str(), name) {
            ("id", Some(d)) => match id {
                "schematic.move" | "schematic.rotate" | "schematic.mirror"
                | "schematic.set_unit" => {
                    json!(symbol("id", &d, true)?.1)
                }
                "schematic.set_field" | "schematic.set_model" | "schematic.swap" => {
                    json!(symbol("id", &d, false)?.1)
                }
                "board.move" | "board.rotate" | "board.flip" | "pour.thermal" => {
                    json!(footprint("id", &d)?)
                }
                _ if id.starts_with("variant.") => {
                    match p.variants.iter().find(|x| x.1.name == d) {
                        Some((k, _)) => json!(k),
                        None => return Err(bad("id", format!("No variant is called {d}"))),
                    }
                }
                _ => continue,
            },
            ("sheet" | "parent" | "same_as", Some(d)) => {
                match p.sheets.iter().find(|x| x.1.name == d) {
                    Some((k, _)) => json!(k),
                    None => return Err(bad(key, format!("No sheet is called {d}"))),
                }
            }
            ("net", Some(n)) if n == "GND" && ground => json!("0"),
            ("nets", None) if ground => {
                let Some(list) = value.as_array() else {
                    continue;
                };
                json!(
                    list.iter()
                        .map(|n| if n == "GND" { json!("0") } else { n.clone() })
                        .collect::<Vec<_>>()
                )
            }
            ("ids" | "symbols", None) => {
                let Some(list) = value.as_array() else {
                    continue;
                };
                let one = |x: &Value| match x.as_str().filter(|s| is_name(s)) {
                    Some(d) => Ok(json!(symbol(key, d, false)?.1)),
                    None => Ok(x.clone()),
                };
                json!(list.iter().map(one).collect::<Res<Vec<_>>>()?)
            }
            ("items", None) => {
                let Some(list) = value.as_array() else {
                    continue;
                };
                let one = |x: &Value| {
                    let text = |k: &str| x[k].as_str().filter(|s| is_name(s));
                    Ok(match (text("Symbol"), text("Footprint")) {
                        (Some(d), _) => json!({"Symbol": symbol("items", d, true)?}),
                        (_, Some(d)) => json!({"Footprint": footprint("items", d)?}),
                        _ => x.clone(),
                    })
                };
                json!(list.iter().map(one).collect::<Res<Vec<_>>>()?)
            }
            _ => continue,
        };
        changed |= *value != new;
        *value = new;
    }
    Ok(changed.then_some(out))
}
