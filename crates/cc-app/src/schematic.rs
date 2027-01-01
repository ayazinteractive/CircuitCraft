//! The Schematic workspace: tools, docks, status bar and what the canvas events do.
mod menu;
mod project;
mod props;
mod table;
#[cfg(test)]
mod tests;

use crate::parts_panel;
use crate::state::AppState;
use cc_canvas::schematic::{Event, GRID, TEXT, hierarchy};
use cc_model::*;
use cc_ui::dock;
use cc_ui::shell::{Button, Section, Status, Tab, Tone};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

/// Parts with a button of their own: name, icon, tooltip.
const PARTS: [(&str, &str, &str); 5] = [
    ("R", "resistor", "Resistor"),
    ("C", "capacitor", "Capacitor"),
    ("L", "inductor", "Inductor"),
    ("1N4148", "diode", "Diode"),
    ("2N3904", "transistor", "Transistor"),
];

/// Data derived from the project; recomputed only when the project changes.
struct Derived {
    project: Arc<Project>,
    /// Pins as in `flat`; wires as they are drawn, for the channels on view.
    nets: Vec<cc_net::Net>,
    /// Every channel written out, and the uses it has.
    flat: Arc<Project>,
    uses: Vec<Use>,
    channel: Option<SheetId>,
    findings: Vec<Finding>,
}
/// The project as it is, the sheet and channel on view, and the project with its active variant and names of the channel.
type Shown = (Arc<Project>, (SheetId, Option<SheetId>), Arc<Project>);
/// View state kept in egui memory between frames.
#[derive(Default)]
struct Local {
    derived: Option<Arc<Derived>>,
    shown: Option<Shown>,
    browser: project::Browser,
    props: props::Props,
    /// The left dock shows the library, not the project.
    library: bool,
    /// Lengths in the status bar are in mil.
    mil: bool,
    /// The last click was on the canvas, so the arrow keys move the selection.
    active: bool,
}
type Shared = Arc<Mutex<Local>>;
fn local(ctx: &egui::Context) -> Shared {
    let key = egui::Id::unique("schematic.local");
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Shared>(key).clone())
}

fn button(id: &str, label: &str, icon: &str, enabled: bool, active: bool) -> Button {
    Button {
        id: id.into(),
        label: label.into(),
        icon: icon.into(),
        enabled,
        active,
    }
}
fn section(title: &str, buttons: Vec<Button>) -> Section {
    Section {
        title: title.into(),
        buttons,
    }
}
pub fn tabs(s: &AppState) -> Vec<Tab> {
    let c = &s.schematic;
    let tool = |name: &str, label, icon| {
        button(&format!("tool.{name}"), label, icon, true, c.tool == name)
    };
    let act = |id: &str, label, enabled| button(id, label, id, enabled, false);
    let parts = PARTS.map(|(name, icon, label)| {
        let active = c.tool == "place"
            && c.source
                .as_ref()
                .is_some_and(|x| cc_library::own_id(name).as_ref() == Some(&x.0));
        button(&format!("place:{name}"), label, icon, true, active)
    });
    let up = parent(s.session.project(), c.sheet).is_some();
    let symbol = !symbols(&c.selected).is_empty();
    let items = movable(&c.selected);
    let update = section(
        "Board",
        vec![button(
            "board.update_from_schematic",
            "Update PCB",
            "pcb",
            true,
            false,
        )],
    );
    vec![
        Tab {
            title: "Draw".into(),
            sections: vec![
                section(
                    "Connect",
                    vec![
                        tool("select", "Select", "select"),
                        tool("wire", "Wire", "wire"),
                        button("menu.power", "Power port", "ground", true, false),
                        tool("no_connect", "No connect", "no_connect"),
                    ],
                ),
                section(
                    "Parts",
                    [button(
                        "tool.part",
                        "Part from the library",
                        "library",
                        true,
                        false,
                    )]
                    .into_iter()
                    .chain(parts)
                    .collect(),
                ),
                section(
                    "Sheets",
                    vec![
                        tool("sheet", "Sheet", "sheet"),
                        tool("port", "Port", "port"),
                        button("sheet.up", "To the parent sheet", "chevron_up", up, false),
                    ],
                ),
                section(
                    "Graphics",
                    vec![
                        tool("text", "Text", "text"),
                        tool("line", "Line", "line"),
                        tool("rectangle", "Rectangle", "rectangle"),
                    ],
                ),
                section(
                    "Arrange",
                    vec![
                        act("rotate", "Rotate", symbol),
                        act("mirror", "Mirror", symbol),
                        button(
                            "menu.align",
                            "Align and distribute",
                            "align_left",
                            items.len() > 1,
                            false,
                        ),
                        act("delete", "Delete", !items.is_empty()),
                    ],
                ),
                update.clone(),
            ],
        },
        Tab {
            title: "Tools".into(),
            sections: vec![
                section(
                    "Names",
                    vec![
                        tool("annotate", "Annotate", "annotate"),
                        tool("replace", "Find and replace", "search"),
                        tool("table", "Parts table", "bom"),
                    ],
                ),
                section(
                    "Check",
                    vec![button(
                        "erc.run",
                        "Electrical rule check",
                        "erc",
                        true,
                        c.findings,
                    )],
                ),
                update,
            ],
        },
    ]
}

/// Undo while something is unfinished takes back that, not the last change of the project.
pub fn step_back(s: &mut AppState) -> bool {
    let c = &mut s.schematic;
    let paste = c.tool == "paste";
    if paste {
        set_tool(s, "select");
    }
    paste || s.schematic.step_back()
}
/// Handles a toolbar button. true = handled.
pub fn action(s: &mut AppState, id: &str) -> bool {
    match id {
        "tool.sheet" => {
            set_tool(s, "sheet");
            let p = s.session.project().clone();
            s.schematic.name = (p.sheets.len() + 1..)
                .map(|n| format!("Sheet {n}"))
                .find(|n| p.sheets.values().all(|x| x.name != *n))
                .unwrap_or_default();
        }
        "tool.text" => {
            set_tool(s, "text");
            s.schematic.name = "Text".into();
        }
        "tool.select" | "tool.wire" | "tool.no_connect" | "tool.port" | "tool.part"
        | "tool.line" | "tool.rectangle" | "tool.annotate" | "tool.replace" | "tool.table" => {
            set_tool(s, id.trim_start_matches("tool."));
            // These ask for something in the right dock.
            s.prefs.right_dock |= ["tool.port", "tool.annotate", "tool.replace"].contains(&id);
        }
        "menu.power" | "menu.align" => s.schematic.menu = id.into(),
        "sheet.up" => {
            let p = s.session.project().clone();
            let uses = p.uses();
            let here = channel(&uses, s.schematic.sheet, s.schematic.channel);
            let up = here.and_then(|u| u.parent).map(|x| x.0);
            if let Some(up) = up.or_else(|| parent(&p, s.schematic.sheet)) {
                go_to(s, up);
            }
        }
        "rotate" | "mirror" => {
            let command = format!("schematic.{id}");
            let all = symbols(&s.schematic.selected).into_iter();
            let cmds: Vec<_> = all
                .map(|sym| (command.clone(), json!({"id": sym})))
                .collect();
            if !cmds.is_empty() {
                let replies = s.batch(&cmds).unwrap_or_default();
                report_cut(s, &replies);
            }
        }
        "delete" => {
            let items = movable(&s.schematic.selected);
            if items.is_empty() {
                return true;
            }
            if s.run("edit.delete", json!({"items": items})).is_some() {
                s.schematic.selected.clear();
            }
        }
        "tidy" => {
            let items = movable(&s.schematic.selected);
            if let Some(v) = s.run("edit.tidy", json!({"items": items}))
                && (v["moved"].as_u64(), v["wires"].as_u64()) == (Some(0), Some(0))
            {
                s.notice = Some("The selection is tidy already.".into());
            }
        }
        "duplicate" => {
            let items = movable(&s.schematic.selected);
            if !items.is_empty() {
                let q = json!({"items": items, "by": Pt::new(2 * GRID, 2 * GRID)});
                let made = s.run("edit.duplicate", q);
                select_new(s, made);
            }
        }
        "select_all" => {
            let id = s.schematic.sheet;
            if let Some(sheet) = s.session.project().sheets.get(&id) {
                s.schematic.selected = cc_canvas::schematic::all_items(id, sheet);
            }
        }
        "show.board" => show_on_board(s),
        // The list shows the findings of the current project, so it stays right after every edit.
        "erc.run" => {
            s.schematic.findings = !s.schematic.findings && s.run(id, json!({})).is_some();
        }
        "board.update_from_schematic" => {
            if let Some(v) = s.run(id, json!({})) {
                s.notice = Some(summary(&v));
            }
        }
        _ => {
            if let Some(name) = id.strip_prefix("place:") {
                pick(s, name, None);
            } else if let Some(how) = id.strip_prefix("align:") {
                let items = movable(&s.schematic.selected);
                s.run("edit.align", json!({"items": items, "how": how}));
            } else {
                return false;
            }
        }
    }
    true
}
/// The footprint of the only selected symbol, if the board has it.
fn on_board(s: &AppState) -> Option<(FootprintId, Pt)> {
    let [id] = selected_here(s)[..] else {
        return None;
    };
    let p = s.session.project();
    let id = p.expanded().footprint_of(id)?;
    Some((id, p.board.as_ref()?.footprints.get(&id)?.at))
}
fn show_on_board(s: &mut AppState) {
    let Some((id, at)) = on_board(s) else {
        s.notice = Some("This part is not on the board yet. Use Update PCB.".into());
        return;
    };
    s.board.selected = vec![Item::Footprint(id)];
    s.board.view.center = (at.x.0 as f64, at.y.0 as f64);
    s.board.fitted = true;
    s.go = Some(crate::state::Workspace::Pcb);
}
/// Says which pins lost a connection; moving a part off a wire is allowed, but never silent.
fn report_cut(s: &mut AppState, replies: &[Value]) {
    if let Some(own) = replies.iter().find_map(|v| v["on_their_own"].as_array()) {
        let own: Vec<&str> = own.iter().filter_map(Value::as_str).collect();
        let own = own.join(", ");
        s.notice = Some(format!("Not in the box, with a sheet of their own: {own}"));
    }
    if let Some(nets) = replies.iter().find_map(|v| v["joined"].as_array()) {
        let nets: Vec<&str> = nets.iter().filter_map(Value::as_str).collect();
        s.notice = Some(format!(
            "Now connected: {}",
            nets.join(if nets.len() > 2 { ", " } else { " and " })
        ));
        return;
    }
    let all = replies.iter().filter_map(|v| v["disconnected"].as_array());
    let cut: Vec<&str> = all.flatten().filter_map(Value::as_str).collect();
    if cut.is_empty() {
        return;
    }
    let shown = cut.iter().take(4).copied().collect::<Vec<_>>().join(", ");
    let more = match cut.len().saturating_sub(4) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    s.notice = Some(format!("Disconnected: {shown}{more}"));
}
fn select_new(s: &mut AppState, made: Option<Value>) {
    let items = made.and_then(|mut v| serde_json::from_value(v["items"].take()).ok());
    if let Some(items) = items {
        s.schematic.selected = items;
    }
}
/// What an update of the board changed, for the notice.
fn summary(v: &Value) -> String {
    let list = v["changes"].as_array().map_or(&[][..], Vec::as_slice);
    if list.is_empty() {
        return "The board already matches the schematic.".into();
    }
    let changes = if list.len() == 1 { "change" } else { "changes" };
    let mut out = format!("{} board {changes}", list.len());
    for x in list.iter().take(8) {
        if let Some(t) = x.as_str().or_else(|| x["message"].as_str()) {
            out += &format!("\n{t}");
        }
    }
    if list.len() > 8 {
        out += &format!("\nand {} more", list.len() - 8);
    }
    out
}
fn set_tool(s: &mut AppState, tool: &str) {
    let c = &mut s.schematic;
    c.tool = tool.into();
    c.draft.clear();
    (c.ghost, c.ghost_part, c.ghost_sheet, c.source) = (None, None, None, None);
    (c.ghost_unit, c.ghost_name, c.ghost_rest) = (0, None, false);
    c.name.clear();
    c.same_as = None;
}
/// Starts placing: `id` is a project part id, the name of a built-in part or "Library:Symbol".
fn pick(s: &mut AppState, id: &str, footprint: Option<String>) {
    let own = cc_library::own_id(id);
    let id = own.as_deref().unwrap_or(id);
    let own = PartId::try_from(id.to_string()).ok();
    let own = own.and_then(|k| Some((k, s.session.project().parts.get(&k)?.clone())));
    let found = match own {
        Some(x) => Ok(x),
        None if id.contains(':') => {
            let part = cc_library::shared().part(id, footprint.as_deref());
            part.map(|part| (PartId::new(), part))
        }
        None => samples::parts()
            .into_iter()
            .find(|x| x.name == id)
            .map(|x| (samples::part_id(id), x))
            .ok_or_else(|| format!("There is no part {id}")),
    };
    match found {
        Ok((key, part)) => {
            set_tool(s, "place");
            s.schematic.ghost = Some(key);
            // The units come one after the other.
            s.schematic.ghost_unit = part.unit_count().min(1);
            s.schematic.ghost_part = Some(part);
            s.schematic.ghost_rot = Angle(0);
            s.schematic.source = Some((id.into(), footprint));
        }
        Err(e) => s.fail(e),
    }
}
/// The units of the part that a component does not have yet.
fn free_units(p: &Project, part: PartId, name: &str) -> Vec<u8> {
    let count = p.parts.get(&part).map_or(0, Part::unit_count);
    let own = p.symbols().filter(|x| x.1.group() == Some((part, name)));
    let own: BTreeSet<u8> = own.map(|x| x.1.unit).collect();
    (1..=count).filter(|u| !own.contains(u)).collect()
}
/// Starts placing the units a component still lacks.
fn place_rest(s: &mut AppState, part: PartId, name: &str) {
    let p = s.session.project().clone();
    let Some(unit) = free_units(&p, part, name).first().copied() else {
        return;
    };
    pick(s, &String::from(part), None);
    s.schematic.ghost_unit = unit;
    s.schematic.ghost_name = Some(name.into());
    s.schematic.ghost_rest = true;
}
/// After a placement, an undo or a delete: which unit hangs at the pointer now.
fn sync_ghost(s: &mut AppState) {
    let c = &s.schematic;
    let (Some(part), Some(name)) = (c.ghost, c.ghost_name.clone()) else {
        return;
    };
    let p = s.session.project();
    let free = free_units(p, part, &name);
    let there = p.symbols().any(|x| x.1.group() == Some((part, &name)));
    if there && free.contains(&c.ghost_unit) {
        return;
    }
    match free.first().filter(|_| there) {
        Some(unit) => s.schematic.ghost_unit = *unit,
        None if s.schematic.ghost_rest => set_tool(s, "select"),
        // The next one is a component of its own.
        None => (s.schematic.ghost_unit, s.schematic.ghost_name) = (1, None),
    }
}
/// Puts the part at the pointer on the sheet: one undo step, whatever it takes.
fn place(s: &mut AppState, sheet: SheetId, part: PartId, at: Pt, rot: Angle) {
    let depth = s.session.undo_depth();
    let source = s.schematic.source.clone();
    let known = s.session.project().parts.contains_key(&part);
    let (mut id, mut footprint) = source.unwrap_or_default();
    if known {
        // A part the project already holds is placed by id, because two parts can share a name.
        id = part.into();
    } else if id.contains(':') {
        let mut q = json!({"part": id});
        if let Some(f) = footprint.take() {
            q["footprint"] = f.into();
        }
        let Some(v) = s.run("library.add", q) else {
            return;
        };
        id = v["id"].as_str().unwrap_or_default().into();
        // The next click places the project's copy.
        if let Ok(own) = PartId::try_from(id.clone()) {
            s.schematic.ghost = Some(own);
            s.schematic.source = None;
        }
    }
    let unit = s.schematic.ghost_unit;
    let mut q = json!({"part": id, "at": at, "rot": rot, "sheet": sheet, "unit": unit});
    if let Some(name) = &s.schematic.ghost_name {
        q["designator"] = name.as_str().into();
    }
    let placed = s.run("schematic.place", q);
    if let Some(v) = placed.as_ref().filter(|_| unit > 0) {
        // A part from the library or a file has the project's id only now.
        let id = serde_json::from_value(v["id"].clone()).ok();
        let y = s.session.project().symbols().find(|x| Some(x.0) == id);
        s.schematic.ghost = y.map(|x| x.1.part).or(s.schematic.ghost);
        s.schematic.ghost_name = v["designator"].as_str().map(Into::into);
    }
    if let (Some(v), Some(f)) = (&placed, footprint) {
        let q = json!({"ids": [v["id"]], "footprint": f});
        s.run("schematic.set_footprint", q);
    }
    sync_ghost(s);
    if s.session.undo_depth() > depth + 1 {
        s.session.squash(depth);
    }
}
/// The clipboard text becomes the ghost of the paste tool.
fn start_paste(s: &mut AppState, text: &str) {
    let Ok(clip @ Value::Object(_)) = serde_json::from_str::<Value>(text) else {
        s.notice = Some("The clipboard holds no part of a schematic.".into());
        return;
    };
    // Pasted into an empty project first: that checks it, and gives the picture for the pointer.
    let mut trial = cc_engine::Session::new(Project::default());
    let made = trial
        .execute("project.new", &json!({}))
        .and_then(|_| trial.execute("edit.paste", &json!({"clip": clip, "at": Pt::default()})));
    match made {
        Ok(_) => {
            set_tool(s, "paste");
            s.schematic.ghost_sheet = Some(trial.project().clone());
            s.schematic.name = text.into();
        }
        Err(e) => s.fail(e.message),
    }
}
fn copy(ctx: &egui::Context, s: &mut AppState) -> bool {
    let items = movable(&s.schematic.selected);
    if items.is_empty() {
        return false;
    }
    let Some(v) = s.run("edit.copy", json!({"items": items})) else {
        return false;
    };
    // The system clipboard is the only one, so a copy can go to another window too.
    ctx.copy_text(v["clip"].to_string());
    true
}
fn parent(p: &Project, id: SheetId) -> Option<SheetId> {
    let mut all = p.sheets.iter();
    all.find(|(k, s)| **k != id && s.children.iter().any(|c| c.sheet == id))
        .map(|(k, _)| *k)
}
fn symbols(items: &[Item]) -> Vec<SymbolId> {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Symbol(_, id) => Some(*id),
            _ => None,
        })
        .collect()
}
/// Without the nets: they are not things on a sheet.
fn movable(items: &[Item]) -> Vec<Item> {
    items
        .iter()
        .filter(|i| !matches!(i, Item::Net(_)))
        .cloned()
        .collect()
}
fn exists(p: &Project, i: &Item) -> bool {
    let on = |s: &SheetId, f: &dyn Fn(&Sheet) -> bool| p.sheets.get(s).is_some_and(f);
    match i {
        Item::Symbol(s, id) => on(s, &|s| s.symbols.contains_key(id)),
        Item::Wire(s, id) => on(s, &|s| s.wires.contains_key(id)),
        Item::Shape(s, id) => on(s, &|s| s.shapes.contains_key(id)),
        Item::Sheet(s, id) => on(s, &|s| s.children.iter().any(|c| c.sheet == *id)),
        _ => true,
    }
}
fn handle(s: &mut AppState, sheet: SheetId, e: Event) {
    match e {
        Event::Select(i) => s.schematic.selected = i.into_iter().collect(),
        Event::SelectMany(all) => s.schematic.selected = all,
        Event::Moved { symbol, to } => {
            let reply = s.run("schematic.move", json!({"id": symbol, "to": to}));
            report_cut(s, reply.as_slice());
        }
        Event::Shift { items, by } => {
            s.run("edit.move", json!({"items": items, "by": by}));
        }
        Event::WireDone(path) => {
            s.run("schematic.wire", json!({"path": path, "sheet": sheet}));
        }
        Event::Place { part, at, rot } => place(s, sheet, part, at, rot),
        Event::NoConnect(at) => {
            let marks = s.session.project().sheets.get(&sheet);
            let marked = marks.is_some_and(|x| x.no_connects.contains(&at));
            // A second click takes the mark away.
            let id = if marked {
                "schematic.unmark"
            } else {
                "schematic.no_connect"
            };
            s.run(id, json!({"at": at, "sheet": sheet}));
        }
        Event::Sheet { at, size } => {
            let name = s.schematic.name.clone();
            let mut p = json!({"name": name, "at": at, "size": size, "parent": sheet});
            if let Some(of) = s.schematic.same_as {
                p["same_as"] = json!(of);
            }
            if s.run("schematic.sheet_add", p).is_some() {
                set_tool(s, "select");
            }
        }
        Event::Port { sheet, at } => {
            if s.schematic.name.trim().is_empty() {
                s.notice = Some("Type a name for the port first.".into());
                return;
            }
            let p = json!({"sheet": sheet, "name": s.schematic.name, "at": at});
            if s.run("schematic.sheet_port", p).is_some() {
                s.schematic.name.clear();
            }
        }
        Event::SheetMoved { sheet, to } => {
            s.run("schematic.sheet_set", json!({"sheet": sheet, "at": to}));
        }
        Event::Enter(id) => go_to(s, id),
        Event::Shape(kind) => {
            s.run("schematic.shape", json!({"sheet": sheet, "kind": kind}));
        }
        Event::Text(at) => {
            let kind = DrawingKind::Text {
                at,
                text: s.schematic.name.clone(),
                height: Nm(TEXT),
                rot: Angle(0),
            };
            let q = json!({"sheet": sheet, "kind": kind});
            if let Some(v) = s.run("schematic.shape", q) {
                set_tool(s, "select");
                let id = serde_json::from_value(v["id"].clone());
                let made = id.map(|id| Item::Shape(sheet, id));
                s.schematic.selected = made.into_iter().collect();
            }
        }
        Event::Paste(at) => {
            let clip: Value = serde_json::from_str(&s.schematic.name).unwrap_or_default();
            let made = s.run(
                "edit.paste",
                json!({"clip": clip, "at": at, "sheet": sheet}),
            );
            if made.is_some() {
                set_tool(s, "select");
                select_new(s, made);
            }
        }
    }
}
/// Shortcuts of commands that need the canvas: command id and toolbar action.
const KEYS: [(&str, &str); 9] = [
    ("schematic.place", "tool.part"),
    ("schematic.wire", "tool.wire"),
    ("schematic.no_connect", "tool.no_connect"),
    ("schematic.sheet_add", "tool.sheet"),
    ("schematic.sheet_port", "tool.port"),
    ("schematic.rotate", "rotate"),
    ("schematic.mirror", "mirror"),
    ("edit.delete", "delete"),
    ("edit.duplicate", "duplicate"),
];
fn keys(ui: &egui::Ui, s: &mut AppState, l: &mut Local) {
    // An open menu has the keyboard too: Esc closes it and changes nothing else.
    if ui.ctx().egui_wants_keyboard_input() || egui::Popup::is_any_open(ui.ctx()) {
        return;
    }
    use egui::{Key, Modifiers};
    for (id, act) in KEYS {
        if s.prefs.take(ui.ctx(), id) {
            if act == "rotate" && s.schematic.tool == "place" {
                let turned = s.schematic.ghost_rot.0 + 90_000;
                s.schematic.ghost_rot = Angle(turned.rem_euclid(360_000));
            } else if act == "delete" && s.schematic.step_back() {
                // The last point of the wire is what the user sees at the pointer.
            } else {
                action(s, act);
            }
        }
    }
    // The window system turns Cmd+C, Cmd+X and Cmd+V into these; the key itself never arrives.
    let (mut copied, mut cut, mut pasted) = (s.prefs.take(ui.ctx(), "edit.copy"), false, None);
    ui.input(|i| {
        for e in &i.events {
            match e {
                egui::Event::Copy => copied = true,
                egui::Event::Cut => cut = true,
                egui::Event::Paste(text) => pasted = Some(text.clone()),
                _ => {}
            }
        }
    });
    if (copied || cut) && copy(ui.ctx(), s) && cut {
        action(s, "delete");
    }
    if let Some(text) = pasted {
        start_paste(s, &text);
    }
    let take = |m, k| {
        ui.input_mut(|i| {
            let hit = i.modifiers.matches_exact(m) && i.key_pressed(k);
            hit && i.consume_key(m, k)
        })
    };
    if take(Modifiers::COMMAND, Key::A) {
        action(s, "select_all");
    }
    if take(Modifiers::NONE, Key::Escape) {
        let resting = s.schematic.tool == "select";
        // One step back at a time: the unfinished drag or line, the tool, then the selection.
        if s.schematic.dragging() {
            s.schematic.step_back();
        } else if s.schematic.draft.is_empty() {
            set_tool(s, "select");
            if resting {
                s.schematic.findings = false;
                s.schematic.selected.clear();
            }
        } else {
            s.schematic.draft.clear();
        }
    }
    if take(Modifiers::COMMAND, Key::F) {
        s.prefs.left_dock = true;
        s.schematic.findings = false;
        l.library = false;
        dock::focus_filter(ui.ctx());
    }
    if take(Modifiers::NONE, Key::Backspace) && !s.schematic.step_back() {
        action(s, "delete");
    }
    if take(Modifiers::NONE, Key::F) {
        (s.schematic.fitted, s.schematic.page) = (false, false);
    }
    if l.active && s.schematic.tool == "select" {
        let items = movable(&s.schematic.selected);
        for (key, x, y) in [
            (Key::ArrowLeft, -GRID, 0),
            (Key::ArrowRight, GRID, 0),
            (Key::ArrowUp, 0, -GRID),
            (Key::ArrowDown, 0, GRID),
        ] {
            if !items.is_empty() && take(Modifiers::NONE, key) {
                s.run("edit.move", json!({"items": items, "by": Pt::new(x, y)}));
            }
        }
    }
}
/// The use of a sheet that is on view: the chosen one, else the first.
fn channel(uses: &[Use], sheet: SheetId, chosen: Option<SheetId>) -> Option<&Use> {
    let mut own = uses.iter().filter(|u| u.drawing == sheet);
    let first = own.clone().next();
    own.find(|u| Some(u.id) == chosen).or(first)
}
/// The symbols as the channel on view has them.
fn in_channel(s: &AppState, ids: &[SymbolId]) -> Vec<SymbolId> {
    let p = s.session.project();
    if !p.has_channels() {
        return ids.to_vec();
    }
    let uses = p.uses();
    let here = channel(&uses, s.schematic.sheet, s.schematic.channel);
    let of = |id: &SymbolId| here.map_or(*id, |u| u.symbol(*id));
    ids.iter().map(of).collect()
}
/// The selected parts, by the ids they have in the nets and on the board.
pub(crate) fn selected_here(s: &AppState) -> Vec<SymbolId> {
    in_channel(s, &symbols(&s.schematic.selected))
}
fn copy_layout(s: &mut AppState, from: &str) {
    let Some(v) = s.run("board.copy_layout", json!({"from": from})) else {
        return;
    };
    let len = |k: &str| v[k].as_array().map_or(0, Vec::len);
    let mut text = format!(
        "Copied the layout of {} to {}.",
        from,
        cc_look::text::count(len("copied"), "channel")
    );
    for (k, one, what) in [
        ("left_out", "net", "with copper that did not fit"),
        ("overlaps", "pair", "of overlapping parts"),
        ("clashes", "place", "too close to other copper"),
        ("locked", "part", "stayed, being locked"),
        ("not_on_board", "part", "not on the board yet"),
    ] {
        if len(k) > 0 {
            text += &format!("\n{} {what}", cc_look::text::count(len(k), one));
        }
    }
    s.notice = Some(text);
}
/// Opens a sheet. Another use of a sheet, or a channel of it, opens the drawing with the names of that channel.
pub(crate) fn go_to(s: &mut AppState, id: SheetId) {
    let p = s.session.project();
    let drawing = p.uses().iter().find(|u| u.id == id).map(|u| u.drawing);
    let known = drawing.unwrap_or_else(|| p.drawing(id));
    (s.schematic.sheet, s.schematic.channel) = (known, drawing.map(|_| id));
    s.schematic.selected.clear();
    s.schematic.draft.clear();
    (s.schematic.fitted, s.schematic.page) = (false, false);
}
fn number(v: Nm, mil: bool) -> String {
    if mil {
        format!("{:.0}", v.0 as f64 / 25_400.0)
    } else {
        format!("{:.2}", v.to_mm())
    }
}
/// The entries on the right of the status bar.
fn status(s: &AppState, l: &Local, d: &Derived) -> Vec<Status> {
    let count = |v| d.findings.iter().filter(|f| f.severity == v).count();
    let (errors, warnings) = (count(Severity::Error), count(Severity::Warning));
    let many = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let (text, tone) = match (errors, warnings) {
        (0, 0) => ("ERC passed".into(), Tone::Good),
        (0, w) => (many(w, "warning"), Tone::Warning),
        (e, 0) => (many(e, "error"), Tone::Error),
        (e, w) => (
            format!("{}, {}", many(e, "error"), many(w, "warning")),
            Tone::Error,
        ),
    };
    let entry = |id: &str, text: String, tone| Status {
        id: id.into(),
        text,
        tone,
    };
    let mut out = vec![entry("erc", text, tone)];
    let p = &d.project;
    let selected = movable(&s.schematic.selected).len();
    if selected > 0 {
        out.push(entry("", format!("{selected} selected"), Tone::Plain));
    }
    if let Some(q) = s.schematic.cursor {
        let at = format!("{}, {}", number(q.x, l.mil), number(q.y, l.mil));
        out.push(entry("", at, Tone::Plain));
    }
    let unit = if l.mil { "mil" } else { "mm" };
    out.push(entry("unit", unit.into(), Tone::Plain));
    let grid = format!("Grid {} {unit}", number(Nm(GRID), l.mil));
    out.push(entry("grid", grid, Tone::Plain));
    // 100 %: ten points for a millimetre.
    let zoom = format!("{:.0}%", s.schematic.view.scale * 1e7);
    out.push(entry("fit", zoom, Tone::Plain));
    // Last, where nothing that comes and goes moves it.
    let own = d.uses.iter().filter(|u| u.drawing == s.schematic.sheet);
    let all = own.count();
    if let Some(u) = channel(&d.uses, s.schematic.sheet, s.schematic.channel).filter(|_| all > 1) {
        let text = format!("Channel {} of {all}", u.name);
        out.push(entry("menu.channel", text, Tone::Plain));
    }
    if let Some(v) = p.active_variant.and_then(|id| p.variants.get(&id)) {
        out.push(entry("variant", format!("Variant {}", v.name), Tone::Plain));
    }
    out
}

/// Status bar, docks and canvas.
pub fn show(ui: &mut egui::Ui, s: &mut AppState) {
    if s.schematic.tool == "table" {
        return dock::stage(ui, |ui| table::show(ui, s));
    }
    let shared = local(ui.ctx());
    let mut guard = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let l = &mut *guard;
    let revision = s.session.revision();
    keys(ui, s, l);
    let p = s.session.project().clone();
    if !p.sheets.contains_key(&s.schematic.sheet) {
        go_to(s, p.root);
    }
    s.schematic.grid_off = !s.prefs.schematic_grid;
    let derived = match &l.derived {
        Some(d) if Arc::ptr_eq(&d.project, &p) && d.channel == s.schematic.channel => d.clone(),
        _ => {
            s.schematic.selected.retain(|i| exists(&p, i));
            let mut findings = cc_net::erc(&p);
            findings.sort_by_key(|f| std::cmp::Reverse(f.severity));
            let uses = p.uses();
            let flat = match p.expanded() {
                std::borrow::Cow::Borrowed(_) => p.clone(),
                std::borrow::Cow::Owned(x) => Arc::new(x),
            };
            let mut nets = cc_net::extract(&p).0;
            if p.has_channels() {
                as_drawn(&p, &uses, s.schematic.channel, &mut nets);
            }
            Arc::new(Derived {
                project: p.clone(),
                nets,
                findings,
                flat,
                uses,
                channel: s.schematic.channel,
            })
        }
    };
    l.derived = Some(derived.clone());
    if s.schematic.tool == "part" {
        // Choosing a part happens in the dock, so there is no such tool on the canvas.
        l.library = true;
        s.prefs.left_dock = true;
        dock::focus_filter(ui.ctx());
        set_tool(s, "select");
    }

    let mut sheets = hierarchy(&p);
    // Another use of a sheet has no page of its own; the channel is chosen beside it.
    sheets.retain(|x| p.drawing(x.0) == x.0);
    let cells: Vec<_> = sheets
        .iter()
        .map(|(id, _)| (p.sheets.get(id).map_or("", |x| &x.name).to_string(), None))
        .collect();
    let old = sheets.iter().position(|x| x.0 == s.schematic.sheet);
    let old = old.unwrap_or(0);
    let mut now = old;
    let entries = status(s, l, &derived);
    match cc_ui::shell::status_bar(ui, &cells, &mut now, &entries).as_deref() {
        Some("erc") => {
            s.schematic.findings = !s.schematic.findings;
            l.library &= !s.schematic.findings;
        }
        Some("unit") => l.mil = !l.mil,
        Some("grid") => s.prefs.schematic_grid = !s.prefs.schematic_grid,
        Some("fit") => (s.schematic.fitted, s.schematic.page) = (false, false),
        // Variants are chosen and changed in the parts table.
        Some("variant") => set_tool(s, "table"),
        Some("menu.channel") => s.schematic.menu = "menu.channel".into(),
        _ => {}
    }
    if now != old
        && let Some((id, _)) = sheets.get(now)
    {
        go_to(s, *id);
    }

    dock::left(ui, "schematic.left", |ui| {
        project::switch(ui, l);
        if l.library {
            if let Some(parts_panel::Event::Place { part, footprint }) = parts_panel::show(ui, s) {
                pick(s, &part, footprint);
                // The next keys, such as R, are for the part at the pointer.
                ui.memory_mut(|m| m.focused().into_iter().for_each(|id| m.surrender_focus(id)));
            }
        } else if s.schematic.findings {
            project::findings(ui, s, &derived);
        } else {
            project::show(ui, s, l, &derived);
        }
    });
    dock::right(ui, "schematic.right", |ui| props::show(ui, s, l, &derived));

    sync_ghost(s);
    let own = &s.session.project().channels;
    let here = channel(&derived.uses, s.schematic.sheet, s.schematic.channel);
    s.schematic.differs = match (here, p.sheets.get(&s.schematic.sheet)) {
        (Some(u), Some(x)) if !own.is_empty() => {
            let all = x.symbols.keys().copied();
            all.filter(|k| own.contains_key(&u.symbol(*k))).collect()
        }
        _ => BTreeSet::new(),
    };
    // The docks may have changed it, and a new paper is fitted only once.
    let on = (s.schematic.sheet, s.schematic.channel);
    let p = shown(l, s.session.project(), on);
    dock::stage(ui, |ui| {
        let canvas = ui.available_rect_before_wrap();
        if let Some(at) = ui.input(|i| {
            i.pointer
                .primary_pressed()
                .then(|| i.pointer.interact_pos())
        }) {
            l.active = at.is_some_and(|q| canvas.contains(q));
        }
        let sheet = s.schematic.sheet;
        s.pointer.canvas[0] = Some(canvas);
        for e in cc_canvas::schematic::show(ui, &p, sheet, &mut s.schematic) {
            handle(s, sheet, e);
        }
        project::welcome(ui, s, canvas);
        let nav = [
            ("fit", "fit", "Fit (F)"),
            ("in", "zoom_in", "Zoom in"),
            ("out", "zoom_out", "Zoom out"),
        ];
        match cc_ui::shell::nav_bar(ui, canvas, &nav).as_deref() {
            Some("fit") => s.schematic.fitted = false,
            Some("in") => s.schematic.view.zoom_at(canvas, canvas.center(), 1.25),
            Some("out") => s.schematic.view.zoom_at(canvas, canvas.center(), 0.8),
            _ => {}
        }
        menu::context(ui, s, &derived);
        menu::quick(ui, s);
    });
    if s.session.revision() != revision {
        // This frame still shows the project before the change.
        ui.ctx().request_repaint();
    }
}
/// What the canvas draws. Applying a variant copies the project, so it is kept until the project changes.
fn shown(l: &mut Local, p: &Arc<Project>, on: (SheetId, Option<SheetId>)) -> Arc<Project> {
    let fresh = |x: &&Shown| Arc::ptr_eq(&x.0, p) && x.1 == on;
    if let Some((_, _, shown)) = l.shown.as_ref().filter(fresh) {
        return shown.clone();
    }
    let new = match p.resolved() {
        std::borrow::Cow::Borrowed(_) => p.clone(),
        std::borrow::Cow::Owned(x) if !p.has_channels() => Arc::new(x),
        std::borrow::Cow::Owned(mut x) => {
            // The drawing with its own ids, and the names and values it has in the channel.
            let mut out = (**p).clone();
            let uses = p.uses();
            if let Some(u) = channel(&uses, on.0, on.1)
                && let Some(from) = x.sheets.get_mut(&u.id)
                && let Some(to) = out.sheets.get_mut(&on.0)
            {
                for (id, y) in &mut to.symbols {
                    if let Some(z) = from.symbols.remove(&u.symbol(*id)) {
                        *y = z;
                    }
                }
            }
            Arc::new(out)
        }
    };
    l.shown = Some((p.clone(), on, new.clone()));
    new
}
/// Gives the wires of the channels on view the ids they are drawn with; those of the others are not on any page.
fn as_drawn(p: &Project, uses: &[Use], chosen: Option<SheetId>, nets: &mut [cc_net::Net]) {
    let mut wires = std::collections::HashMap::new();
    for (id, sheet) in &p.sheets {
        if let Some(u) = channel(uses, *id, chosen) {
            wires.extend(sheet.wires.keys().map(|w| ((u.id, u.wire(*w)), (*id, *w))));
        }
    }
    for n in nets {
        n.wires = n
            .wires
            .iter()
            .filter_map(|w| wires.get(w).copied())
            .collect();
    }
}
/// The items, plus the wires of every net among them.
fn with_wires(d: &Derived, mut items: Vec<Item>) -> Vec<Item> {
    let named: BTreeSet<_> = items
        .iter()
        .filter_map(|i| match i {
            Item::Net(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    let nets = d.nets.iter().filter(|n| named.contains(&n.name));
    let wires = nets.flat_map(|n| &n.wires);
    items.extend(wires.map(|(sh, w)| Item::Wire(*sh, *w)));
    items
}
