//! Child sheets, their ports and net names.
use crate::CommandError;
use crate::channels::own;
use crate::edit_ops::shift;
use crate::rules::free_name;
use crate::run::{GRID, Res, bad, missing, params, sheet_mut};
use cc_model::*;
use serde_json::{Value, json};
use std::sync::Arc;

params! {
    SheetAdd { name: String, at: Pt, size: Option<Pt>, parent: Option<SheetId>, same_as: Option<SheetId> }
    PortP { sheet: SheetId, name: String, at: Pt }
    SheetSet { sheet: SheetId, name: Option<String>, at: Option<Pt>, size: Option<Pt>, channels: Option<u16> }
    PortDelete { sheet: SheetId, name: String }
    NetRename { sheet: SheetId, wire: WireId, name: String }
}
/// "/" separates the sheet from the label in a net name.
/// Names end up in netlists and on the sheet, one per line.
pub fn one_line(field: &str, name: &str) -> Res<()> {
    if name.chars().any(char::is_control) {
        return Err(bad(field, "A name must be a single line of text"));
    }
    if name.chars().nth(MAX_NAME).is_some() {
        let message = format!("A name must not be longer than {MAX_NAME} characters");
        return Err(bad(field, message));
    }
    Ok(())
}
pub fn no_slash(field: &str, name: &str) -> Res<()> {
    one_line(field, name)?;
    if name.contains('/') {
        return Err(bad(
            field,
            "Name must not contain \"/\"; it separates sheet and net names",
        ));
    }
    Ok(())
}
pub fn add(next: &mut Arc<Project>, q: SheetAdd) -> Res<Value> {
    let p = Arc::make_mut(next);
    let parent = sheet_mut(p, q.parent)?.0;
    no_slash("name", &q.name)?;
    let name = free_name("name", &q.name, p.sheets.values().map(|s| s.name.as_str()))?;
    let drawing = q.same_as.map(|id| p.drawing(id));
    if drawing == Some(p.root) {
        return Err(bad("same_as", "The main sheet cannot be used again"));
    }
    let like = match drawing {
        Some(id) => Some(box_of(p, id).map_err(|e| CommandError {
            field: Some("same_as".into()),
            ..e
        })?)
        .cloned(),
        None => None,
    };
    let size = q.size.or(like.as_ref().map(|c| c.size));
    let size = size.unwrap_or(Pt::new(20 * GRID, 16 * GRID));
    if size.x.0 <= 0 || size.y.0 <= 0 {
        return Err(bad("size", "Width and height must be greater than zero"));
    }
    let id = SheetId::new();
    let sheet = Sheet {
        name,
        same_as: drawing,
        ..Default::default()
    };
    // The same ports, unless the box is too small for them.
    let ports = like.iter().flat_map(|c| {
        let rel = c.ports.iter().map(|(n, at)| (n.clone(), *at - c.at));
        rel.filter(|(n, _)| !n.starts_with("Repeat("))
            .map(|(n, d)| {
                let x = if d.x == c.size.x { size.x } else { d.x };
                let y = if d.y == c.size.y { size.y } else { d.y };
                (n, Pt { x, y })
            })
            .filter(|(_, d)| d.x <= size.x && d.y <= size.y)
            .map(|(n, d)| (n, q.at + d))
    });
    let ports = ports.collect();
    p.sheets.insert(id, sheet);
    sheet_mut(p, Some(parent))?.1.children.push(SheetRef {
        sheet: id,
        at: q.at,
        size,
        ports,
        repeat: 0,
        channel: None,
    });
    p.check_channels()
        .map_err(|m| bad("same_as", format!("This cannot be placed here: {m}")))?;
    Ok(json!({"id": id}))
}
pub fn port(next: &mut Arc<Project>, q: PortP) -> Res<Value> {
    let p = Arc::make_mut(next);
    let harnesses = &p.harnesses;
    let r = p
        .sheets
        .values_mut()
        .flat_map(|s| &mut s.children)
        .find(|c| c.sheet == q.sheet)
        .ok_or_else(|| missing("child sheet"))?;
    no_slash("name", &q.name)?;
    if q.name.contains("Repeat(") {
        let own = (q.name.trim().strip_prefix("Repeat(")).and_then(|n| n.strip_suffix(')'));
        if r.repeat == 0
            || own
                .is_none_or(|n| n.trim().is_empty() || cc_net::bus_members(harnesses, n).is_some())
        {
            return Err(bad(
                "name",
                "Repeat(IN) is a port of a sheet box with several channels, and IN one wire inside it; set the channels with schematic.sheet_set first",
            ));
        }
    }
    let name = free_name("name", &q.name, r.ports.iter().map(|x| x.0.as_str()))?;
    let (lo, hi) = (r.at, r.at + r.size);
    let inside = (lo.x..=hi.x).contains(&q.at.x) && (lo.y..=hi.y).contains(&q.at.y);
    let edge = q.at.x == lo.x || q.at.x == hi.x || q.at.y == lo.y || q.at.y == hi.y;
    if !inside || !edge {
        return Err(bad(
            "at",
            format!(
                "A port must be on the edge of the sheet box, from ({}, {}) to ({}, {})",
                lo.x.0, lo.y.0, hi.x.0, hi.y.0
            ),
        ));
    }
    if let Some((other, _)) = r.ports.iter().find(|x| x.1 == q.at) {
        return Err(bad("at", format!("Port {other} is already at this point")));
    }
    r.ports.push((name, q.at));
    Ok(json!({}))
}
fn box_of(p: &mut Project, sheet: SheetId) -> Res<&mut SheetRef> {
    p.sheets
        .values_mut()
        .flat_map(|s| &mut s.children)
        .find(|c| c.sheet == sheet)
        .ok_or_else(|| missing("child sheet"))
}
/// Renames, moves or resizes a child sheet. Ports keep their place on the box.
pub fn set(next: &mut Arc<Project>, q: SheetSet) -> Res<Value> {
    let p = Arc::make_mut(next);
    if let Some(name) = &q.name {
        no_slash("name", name)?;
        let others = p.sheets.iter().filter(|(id, _)| **id != q.sheet);
        let name = free_name("name", name, others.map(|(_, s)| s.name.as_str()))?;
        p.sheets
            .get_mut(&q.sheet)
            .ok_or_else(|| missing("sheet"))?
            .name = name;
    }
    let mut out = json!({});
    if let Some(n) = q.channels {
        if !(1..=MAX_REPEAT).contains(&n) {
            return Err(bad("channels", format!("From 1 to {MAX_REPEAT} channels")));
        }
        out = own::set_count(p, q.sheet, n)?;
        p.check_channels().map_err(|m| bad("channels", m))?;
    }
    if q.at.is_none() && q.size.is_none() {
        return Ok(out);
    }
    // Moving the box takes its wires along, like any other move.
    let at = box_of(p, q.sheet)?.at;
    let by = q.at.map(|to| to - at).filter(|by| *by != Pt::default());
    let parent = p
        .sheets
        .iter()
        .find(|(_, s)| s.children.iter().any(|c| c.sheet == q.sheet));
    if let (Some(by), Some(parent)) = (by, parent.map(|x| *x.0)) {
        shift::shift(next, &[(vec![Item::Sheet(parent, q.sheet)], by)])?;
    }
    let nets = cc_net::extract(next).0;
    let p = Arc::make_mut(next);
    let r = box_of(p, q.sheet)?;
    let (at, size) = (r.at, q.size.unwrap_or(r.size));
    if size.x.0 <= 0 || size.y.0 <= 0 {
        return Err(bad("size", "Width and height must be greater than zero"));
    }
    for (name, port) in &mut r.ports {
        let rel = *port - r.at;
        // A port on the right or bottom edge follows that edge.
        let x = if rel.x == r.size.x { size.x } else { rel.x };
        let y = if rel.y == r.size.y { size.y } else { rel.y };
        if x > size.x || y > size.y {
            return Err(bad("size", format!("Port {name} would fall off the box")));
        }
        *port = at + Pt { x, y };
    }
    r.size = size;
    // A port that followed an edge may have left its wire, or arrived on another one.
    let after = cc_net::extract(p).0;
    if let Some((i, _)) = shift::mixed(&after, &nets) {
        out["disconnected"] = json!([format!("sheet box from net {}", nets[i].name.0)]);
    }
    if let Some((_, all)) = shift::mixed(&nets, &after) {
        let names: Vec<&NetName> = all.into_iter().map(|i| &nets[i].name).collect();
        out["joined"] = json!(names);
    }
    Ok(out)
}
pub fn delete_port(next: &mut Arc<Project>, q: PortDelete) -> Res<Value> {
    let r = box_of(Arc::make_mut(next), q.sheet)?;
    let before = r.ports.len();
    r.ports.retain(|x| x.0 != q.name);
    if r.ports.len() == before {
        return Err(missing(&format!("port {}", q.name)));
    }
    Ok(json!({}))
}
/// Removes the box and the child sheet with every sheet below it.
pub fn remove(p: &mut Project, parent: SheetId, child: SheetId) -> bool {
    let Some(s) = p.sheets.get_mut(&parent) else {
        return false;
    };
    let before = s.children.len();
    s.children.retain(|c| c.sheet != child);
    if s.children.len() == before {
        return false;
    }
    let mut todo = vec![child];
    while let Some(id) = todo.pop() {
        if let Some(s) = p.sheets.remove(&id) {
            todo.extend(s.children.iter().map(|c| c.sheet));
        }
    }
    true
}
/// Renames the net a wire belongs to: every label of that net on the sheet changes, or the wire gets one.
/// An empty name clears only this wire's label.
pub fn rename_net(next: &mut Arc<Project>, q: NetRename) -> Res<Value> {
    one_line("name", &q.name)?;
    let sheet = next.sheets.get(&q.sheet).ok_or_else(|| missing("sheet"))?;
    let wire = sheet.wires.get(&q.wire).ok_or_else(|| missing("wire"))?;
    let name = q.name.trim();
    let mut labels = vec![q.wire];
    if !name.is_empty() {
        free_name("name", name, std::iter::empty())?;
        let nets = cc_net::extract(next).0;
        let uses = crate::channels::shown(next, q.sheet)?;
        // Labels of one net in every channel: what only one of them joins outside stays apart in the others.
        let mut same: std::collections::BTreeSet<WireId> = (sheet.wires.iter())
            .filter(|(_, w)| w.net_name.is_some())
            .map(|x| *x.0)
            .collect();
        for u in &uses {
            let own = nets
                .iter()
                .find(|n| n.wires.contains(&(u.id, u.wire(q.wire))));
            let own = own.ok_or_else(|| missing("net of the wire"))?;
            same.retain(|w| own.wires.contains(&(u.id, u.wire(*w))));
        }
        labels.extend(same);
        let ports: Vec<&str> = next
            .sheets
            .values()
            .flat_map(|s| &s.children)
            .filter(|c| next.drawing(c.sheet) == q.sheet)
            .flat_map(|c| &c.ports)
            .map(|x| x.0.trim())
            .map(|n| {
                n.strip_prefix("Repeat(")
                    .and_then(|n| n.strip_suffix(')'))
                    .unwrap_or(n)
            })
            .collect();
        let cut = labels
            .iter()
            .filter_map(|w| sheet.wires.get(w)?.net_name.as_deref())
            .find(|n| *n != name && ports.contains(n));
        if let Some(port) = cut {
            return Err(bad(
                "name",
                format!(
                    "This would disconnect the sheet port {port}; clear the wire's name first if you want that"
                ),
            ));
        }
    } else if wire.net_name.is_none() {
        return Ok(json!({}));
    }
    let new = (!name.is_empty()).then(|| name.to_owned());
    let sheet = sheet_mut(Arc::make_mut(next), Some(q.sheet))?.1;
    for id in labels {
        if let Some(w) = sheet.wires.get_mut(&id) {
            w.net_name.clone_from(&new);
        }
    }
    Ok(json!({}))
}
