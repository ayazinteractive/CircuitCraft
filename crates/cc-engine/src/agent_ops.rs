//! What makes the program usable without seeing it: pictures, connecting pins by net name, and names in place of ids.
use crate::run::{GRID, Res, bad, board, failed, missing, on_wire, params, parse, pins, sheet_mut};
use crate::{Access, CommandSpec, Effect};
use cc_model::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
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
    ViewP { what: What, sheet: Option<SheetId>, layers: Option<Vec<LayerId>>, #[serde(default)] back: bool, region: Option<[Pt; 2]>, marks: Option<bool> }
}
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "schematic.net" => parse(v).and_then(|q| net(next, q)),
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
            Some((d, _)) => bad("pins", format!("No symbol is called {d}")),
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
                pins(p, sheet).into_iter().map(|x| x.1).filter(|x| *x != at).collect()
            };
            let s = next.sheets.get(&sheet).ok_or_else(|| missing("sheet"))?;
            let touching = s.wires.values().any(|w| on_wire(at, &w.path));
            if touching || others(next).contains(&at) {
                let own = cc_net::extract(next).0;
                let own = own.iter().find(|n| {
                    n.pins.iter().any(|(_, r)| {
                        pins(next, sheet).iter().any(|x| x.0 == *r && x.1 == at)
                    })
                });
                if own.is_some_and(|n| n.name == label) {
                    continue;
                }
                let on = own.map_or("another net", |n| n.name.0.as_str());
                let message = format!("{pin} is already connected to {on}; delete that wire first or use net.rename");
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
            let path = [2, 1, 3, 4, 5, 6].map(|n| [at, end(n)]).into_iter().find(free);
            let path = path.ok_or_else(|| {
                bad("pins", format!("There is no room for a wire at {pin}; move the symbols apart"))
            })?;
            let end = path[1];
            let wire = json!({"path": path, "sheet": sheet, "net_name": if ground { "" } else { name }});
            crate::run::run("schematic.wire", &wire, next, 0, &Access::default())?;
            if ground {
                let part = json!({"part": "GND", "at": end, "sheet": sheet});
                crate::run::run("schematic.place", &part, next, 0, &Access::default())?;
            }
            added += 1;
        }
    }
    let nets = cc_net::extract(next).0;
    let count = nets.iter().find(|n| n.name == label).map_or(0, |n| n.pins.len());
    Ok(json!({"net": label, "wires_added": added, "pins_on_net": count}))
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
                        Item::Symbol(s, _) | Item::Wire(s, _) | Item::Shape(s, _) | Item::Sheet(s, _) => *s == sheet,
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
            shot.open = cc_net::ratsnest(b).into_iter().map(|x| (x.1, x.2)).collect();
            if !shot.open.is_empty() {
                notes.push(format!("{} connections are not routed (magenta lines)", shot.open.len()));
            }
            if wanted {
                findings = cc_drc::Drc::new(&p).check(&access.cancel);
            }
            let marks = marks(&mut findings, &mut shot, &mut notes);
            let layers = q.layers.unwrap_or_else(|| {
                let copper = b.layers.iter().filter(|l| l.kind == LayerKind::Copper);
                copper.map(|l| l.id).chain([if q.back { B_SILK } else { F_SILK }]).collect()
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
fn marks(findings: &mut Vec<Finding>, shot: &mut cc_fab::Shot, notes: &mut Vec<String>) -> Vec<String> {
    let inside = |q: Pt| {
        shot.region.is_none_or(|(a, b)| {
            (a.x.min(b.x)..=a.x.max(b.x)).contains(&q.x) && (a.y.min(b.y)..=a.y.max(b.y)).contains(&q.y)
        })
    };
    findings.retain(|f| f.at.is_some_and(inside));
    if findings.len() > MARKS {
        notes.push(format!("Only the first {MARKS} of {} findings are marked", findings.len()));
    }
    findings.truncate(MARKS);
    shot.marks = findings.iter().filter_map(|f| f.at).collect();
    (1..).zip(&*findings).map(|(i, f)| format!("{i}: {}", f.message)).collect()
}

/// Ids are 32 hex digits. Anything else in their place is taken as a name: a designator for a symbol or a footprint, the
/// name of a sheet or a variant.
pub fn resolve(id: &str, v: &Value, p: &Project) -> Res<Option<Value>> {
    let is_name = |s: &str| s.len() != 32 || !s.bytes().all(|b| b.is_ascii_hexdigit());
    let symbol = |field: &str, d: &str, one: bool| -> Res<(SheetId, SymbolId)> {
        let mut own = p.sheets.iter().flat_map(|(k, s)| s.symbols.iter().map(move |y| (*k, y)));
        let mut own = own.by_ref().filter(|(_, y)| y.1.designator == d);
        let first = own.next().ok_or_else(|| bad(field, format!("No symbol is called {d}")))?;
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
    let mut out = v.clone();
    let Some(o) = out.as_object_mut() else {
        return Ok(None);
    };
    let mut changed = false;
    for (key, value) in o.iter_mut() {
        let name = value.as_str().filter(|s| is_name(s)).map(str::to_owned);
        let new = match (key.as_str(), name) {
            ("id", Some(d)) => match id {
                "schematic.move" | "schematic.rotate" | "schematic.mirror" | "schematic.set_unit" => {
                    json!(symbol("id", &d, true)?.1)
                }
                "schematic.set_field" | "schematic.set_model" => json!(symbol("id", &d, false)?.1),
                "board.move" | "board.rotate" | "board.flip" => json!(footprint("id", &d)?),
                _ if id.starts_with("variant.") => match p.variants.iter().find(|x| x.1.name == d) {
                    Some((k, _)) => json!(k),
                    None => return Err(bad("id", format!("No variant is called {d}"))),
                },
                _ => continue,
            },
            ("sheet" | "parent", Some(d)) => match p.sheets.iter().find(|x| x.1.name == d) {
                Some((k, _)) => json!(k),
                None => return Err(bad(key, format!("No sheet is called {d}"))),
            },
            ("ids" | "symbols", None) => {
                let Some(list) = value.as_array() else { continue };
                let one = |x: &Value| match x.as_str().filter(|s| is_name(s)) {
                    Some(d) => Ok(json!(symbol(key, d, false)?.1)),
                    None => Ok(x.clone()),
                };
                json!(list.iter().map(one).collect::<Res<Vec<_>>>()?)
            }
            ("items", None) => {
                let Some(list) = value.as_array() else { continue };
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
