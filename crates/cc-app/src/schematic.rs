use crate::state::AppState;
use cc_canvas::schematic::Event;
use cc_model::*;
use cc_ui::forms::Action;
use cc_ui::shell::{Button, Section, Tab};
use cc_ui::tree::{self, Row};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

const PARTS: [&str; 7] = ["R", "C", "V", "GND", "VCC", "1N4148", "2N3904"];

/// Data derived from the project; recomputed only when the project changes.
struct Derived {
    project: Arc<Project>,
    nets: Vec<cc_net::Net>,
    findings: Vec<Finding>,
}
#[derive(Clone, Default)]
struct Form {
    item: Option<Item>,
    revision: u64,
    designator: String,
    value: String,
    part: String,
    net: String,
}
/// View state kept in egui memory between frames.
#[derive(Clone, Default)]
struct Local {
    derived: Option<Arc<Derived>>,
    closed: BTreeSet<String>,
    form: Form,
    picker: Picker,
}
#[derive(Clone, Default)]
struct Picker {
    open: bool,
    query: String,
    /// The query and project revision `rows` belong to
    found: Option<(String, u64)>,
    rows: Arc<Vec<Row>>,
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
    let mut place = vec![
        tool("select", "Select", "select"),
        tool("wire", "Wire", "wire"),
        tool("no_connect", "No connect", "no_connect"),
        tool("part", "Part", "search"),
    ];
    place.extend(PARTS.map(|n| {
        let active = c.tool == "place" && c.ghost == Some(samples::part_id(n));
        button(&format!("place:{n}"), n, "part", true, active)
    }));
    let up = parent(s.session.project(), c.sheet).is_some();
    let symbol = !symbols(&c.selected).is_empty();
    vec![
        Tab {
            title: "Draw".into(),
            sections: vec![
                section("Place", place),
                section(
                    "Sheets",
                    vec![
                        tool("sheet", "Sheet", "sheet"),
                        tool("port", "Port", "port"),
                        button("sheet.up", "To parent", "home", up, false),
                    ],
                ),
                section(
                    "Arrange",
                    vec![
                        button("rotate", "Rotate", "rotate", symbol, false),
                        button("mirror", "Mirror", "mirror", symbol, false),
                        button(
                            "delete",
                            "Delete",
                            "delete",
                            !deletable(&c.selected).is_empty(),
                            false,
                        ),
                    ],
                ),
            ],
        },
        Tab {
            title: "Check".into(),
            sections: vec![section(
                "Check",
                vec![
                    button("erc.run", "Run ERC", "erc", true, c.findings),
                    button("net.list", "Net list", "netlist", true, false),
                ],
            )],
        },
        Tab {
            title: "Transfer".into(),
            sections: vec![section(
                "Board",
                vec![button(
                    "board.update_from_schematic",
                    "Update board",
                    "board",
                    true,
                    false,
                )],
            )],
        },
    ]
}

/// Handles a ribbon button. true = handled.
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
        "tool.select" | "tool.wire" | "tool.no_connect" | "tool.port" | "tool.part" => {
            set_tool(s, id.trim_start_matches("tool."));
        }
        "sheet.up" => {
            if let Some(up) = parent(s.session.project(), s.schematic.sheet) {
                go_to(s, up);
            }
        }
        "rotate" | "mirror" => {
            for sym in symbols(&s.schematic.selected) {
                s.run(&format!("schematic.{id}"), json!({"id": sym}));
            }
        }
        "delete" => {
            let items = deletable(&s.schematic.selected);
            if !items.is_empty() && s.run("edit.delete", json!({"items": items})).is_some() {
                s.schematic.selected.clear();
            }
        }
        // The list shows the findings of the current project, so it stays right after every edit.
        "erc.run" => {
            s.schematic.findings = !s.schematic.findings && s.run(id, json!({})).is_some();
        }
        "net.list" | "board.update_from_schematic" => {
            if let Some(v) = s.run(id, json!({})) {
                s.notice = Some(summary(id, &v));
            }
        }
        _ => match id.strip_prefix("place:") {
            Some(name) => {
                if let Some(part) = samples::parts().into_iter().find(|x| x.name == name) {
                    place(s, samples::part_id(name), part);
                }
            }
            None => return false,
        },
    }
    true
}
fn summary(id: &str, v: &Value) -> String {
    let (key, what) = match id {
        "net.list" => ("nets", "nets"),
        _ => ("changes", "board changes"),
    };
    let list = v[key].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut out = format!("{} {what}", list.len());
    for x in list.iter().take(8) {
        if let Some(t) = [x, &x["message"], &x["name"]]
            .iter()
            .find_map(|t| t.as_str())
        {
            out += &format!("\n{t}");
        }
    }
    out
}
fn set_tool(s: &mut AppState, tool: &str) {
    s.schematic.tool = tool.into();
    s.schematic.draft.clear();
    s.schematic.ghost = None;
    s.schematic.ghost_part = None;
    s.schematic.name.clear();
}
fn place(s: &mut AppState, id: PartId, part: Part) {
    set_tool(s, "place");
    s.schematic.ghost = Some(id);
    s.schematic.ghost_part = Some(part);
    s.schematic.ghost_rot = Angle(0);
}
fn parent(p: &Project, id: SheetId) -> Option<SheetId> {
    let mut all = p.sheets.iter();
    all.find(|(k, s)| **k != id && s.children.iter().any(|c| c.sheet == id))
        .map(|(k, _)| *k)
}
/// Sheets with their depth, each parent before its children; sheets the root does not reach come last.
fn hierarchy(p: &Project) -> Vec<(SheetId, usize)> {
    let mut out: Vec<(SheetId, usize)> = Vec::new();
    let mut seen = BTreeSet::new();
    for start in std::iter::once(&p.root).chain(p.sheets.keys()) {
        let mut todo = vec![(*start, 0)];
        while let Some((id, depth)) = todo.pop() {
            let Some(sheet) = p.sheets.get(&id) else {
                continue;
            };
            if seen.insert(id) {
                out.push((id, depth));
                let children = sheet.children.iter().rev();
                todo.extend(children.map(|c| (c.sheet, depth + 1)));
            }
        }
    }
    out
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
fn deletable(items: &[Item]) -> Vec<Item> {
    items
        .iter()
        .filter(|i| !matches!(i, Item::Net(_)))
        .cloned()
        .collect()
}
fn exists(p: &Project, i: &Item) -> bool {
    match i {
        Item::Symbol(s, id) => p.sheets.get(s).is_some_and(|s| s.symbols.contains_key(id)),
        Item::Wire(s, id) => p.sheets.get(s).is_some_and(|s| s.wires.contains_key(id)),
        Item::Sheet(s, id) => p
            .sheets
            .get(s)
            .is_some_and(|s| s.children.iter().any(|c| c.sheet == *id)),
        _ => true,
    }
}
fn handle(s: &mut AppState, sheet: SheetId, e: Event) {
    match e {
        Event::Select(i) => s.schematic.selected = i.into_iter().collect(),
        Event::Moved { symbol, to } => {
            s.run("schematic.move", json!({"id": symbol, "to": to}));
        }
        Event::WireDone(path) => {
            s.run("schematic.wire", json!({"path": path, "sheet": sheet}));
        }
        Event::Place { part, at, rot } => {
            // A part the project already holds is placed by id, because two parts can share a name.
            let name = if s.session.project().parts.contains_key(&part) {
                String::from(part)
            } else {
                let ghost = s.schematic.ghost_part.as_ref();
                ghost.map_or_else(String::new, |x| x.name.clone())
            };
            s.run(
                "schematic.place",
                json!({"part": name, "at": at, "rot": rot, "sheet": sheet}),
            );
        }
        Event::NoConnect(at) => {
            s.run("schematic.no_connect", json!({"at": at, "sheet": sheet}));
        }
        Event::Sheet { at, size } => {
            let name = s.schematic.name.clone();
            let p = json!({"name": name, "at": at, "size": size, "parent": sheet});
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
    }
}
/// Shortcuts of commands that need the canvas: command id and ribbon action.
const KEYS: [(&str, &str); 8] = [
    ("schematic.place", "tool.part"),
    ("schematic.wire", "tool.wire"),
    ("schematic.no_connect", "tool.no_connect"),
    ("schematic.sheet_add", "tool.sheet"),
    ("schematic.sheet_port", "tool.port"),
    ("schematic.rotate", "rotate"),
    ("schematic.mirror", "mirror"),
    ("edit.delete", "delete"),
];
fn keys(ui: &egui::Ui, s: &mut AppState) {
    if ui.ctx().egui_wants_keyboard_input() {
        return;
    }
    use egui::Key;
    for (id, act) in KEYS {
        if s.prefs.take(ui.ctx(), id) {
            if act == "rotate" && s.schematic.tool == "place" {
                let turned = s.schematic.ghost_rot.0 + 90_000;
                s.schematic.ghost_rot = Angle(turned.rem_euclid(360_000));
            } else {
                action(s, act);
            }
        }
    }
    let hit = |k| ui.input(|i| i.key_pressed(k) && !i.modifiers.any());
    if hit(Key::Escape) {
        set_tool(s, "select");
        s.schematic.findings = false;
    }
    if hit(Key::Backspace) {
        action(s, "delete");
    }
    if hit(Key::F) {
        s.schematic.fitted = false;
    }
}

fn rows(p: &Project, d: &Derived, l: &Local, c: &cc_canvas::schematic::State) -> Vec<Row> {
    let (now, selected) = (c.sheet, &c.selected);
    let mut out = Vec::new();
    let mut group =
        |id: &str, label: &str, icon: &str, items: Vec<(String, String, usize, bool)>| {
            let open = !l.closed.contains(id);
            let row = |id, label, depth, open, selected| Row {
                id,
                label,
                icon: icon.into(),
                depth,
                open,
                visible: None,
                selected,
            };
            out.push(row(id.into(), label.into(), 0, Some(open), false));
            if open {
                out.extend(
                    items
                        .into_iter()
                        .map(|(i, n, depth, sel)| row(i, n, 1 + depth, None, sel)),
                );
            }
        };
    let sheets = hierarchy(p).into_iter();
    group(
        "g:sheets",
        "Sheets",
        "sheet",
        sheets
            .filter_map(|(id, depth)| {
                let name = p.sheets.get(&id)?.name.clone();
                Some((
                    format!("sheet:{}", String::from(id)),
                    name,
                    depth,
                    id == now,
                ))
            })
            .collect(),
    );
    let mut parts: Vec<_> = p
        .sheets
        .get(&now)
        .into_iter()
        .flat_map(|s| &s.symbols)
        .map(|(id, y)| {
            let value = y.fields.get("value").map_or("", String::as_str);
            (
                format!("sym:{}", String::from(*id)),
                format!("{} {value}", y.designator).trim_end().to_string(),
                0,
                selected.contains(&Item::Symbol(now, *id)),
            )
        })
        .collect();
    parts.sort_by(|a, b| a.1.cmp(&b.1));
    group("g:parts", "Components", "part", parts);
    let nets = d.nets.iter().map(|n| {
        let sel = selected.contains(&Item::Net(n.name.clone()));
        (format!("net:{}", n.name.0), n.name.0.clone(), 0, sel)
    });
    group("g:nets", "Nets", "net", nets.collect());
    out
}
fn browse(s: &mut AppState, l: &mut Local, d: &Derived, e: tree::Event) {
    let id = match e {
        tree::Event::Eye(_) => return,
        tree::Event::Toggle(id) => id,
        tree::Event::Select(id) => id,
    };
    match id.split_once(':') {
        Some(("g", _)) => {
            if !l.closed.remove(&id) {
                l.closed.insert(id);
            }
        }
        Some(("sheet", h)) => {
            if let Ok(id) = SheetId::try_from(h.to_string()) {
                go_to(s, id);
            }
        }
        Some(("sym", h)) => {
            if let Ok(id) = SymbolId::try_from(h.to_string()) {
                s.schematic.selected = vec![Item::Symbol(s.schematic.sheet, id)];
            }
        }
        Some(("net", name)) => {
            s.schematic.selected = with_wires(d, vec![Item::Net(NetName(name.into()))]);
        }
        _ => {}
    }
}
/// The items, plus the wires of every net among them.
fn with_wires(d: &Derived, mut items: Vec<Item>) -> Vec<Item> {
    let named = |n: &&cc_net::Net| items.contains(&Item::Net(n.name.clone()));
    let wires = d.nets.iter().filter(named).flat_map(|n| &n.wires);
    let wires: Vec<_> = wires.map(|(sh, w)| Item::Wire(*sh, *w)).collect();
    items.extend(wires);
    items
}
fn go_to(s: &mut AppState, id: SheetId) {
    s.schematic.sheet = id;
    s.schematic.selected.clear();
    s.schematic.draft.clear();
    s.schematic.fitted = false;
}
/// Opens the finding's sheet, selects what it is about and puts it in the middle of the canvas.
fn reveal(s: &mut AppState, d: &Derived, f: &Finding) {
    let p = d.project.clone();
    let mut items = with_wires(d, f.subjects.clone());
    items.retain(|i| exists(&p, i));
    let place = items.iter().find_map(|i| match i {
        Item::Symbol(sh, id) => Some((*sh, p.sheets.get(sh)?.symbols.get(id)?.at)),
        Item::Wire(sh, id) => Some((*sh, *p.sheets.get(sh)?.wires.get(id)?.path.first()?)),
        Item::Sheet(sh, id) => {
            let children = &p.sheets.get(sh)?.children;
            Some((*sh, children.iter().find(|c| c.sheet == *id)?.at))
        }
        _ => None,
    });
    let sheet = place.map_or(s.schematic.sheet, |x| x.0);
    if sheet != s.schematic.sheet {
        go_to(s, sheet);
    }
    s.schematic.selected = items;
    if let Some(at) = f.at.or(place.map(|x| x.1)) {
        s.schematic.view.center = (at.x.0 as f64, at.y.0 as f64);
        s.schematic.fitted = true;
    }
}
fn finding_rows(findings: &[Finding]) -> Vec<Row> {
    let row = |(i, f): (usize, &Finding)| Row {
        id: i.to_string(),
        label: format!("{:?}: {}", f.severity, f.message),
        icon: "erc".into(),
        depth: 0,
        open: None,
        visible: None,
        selected: false,
    };
    findings.iter().enumerate().map(row).collect()
}

/// The search box over `library.search`; a click or Enter starts placing the part.
fn picker(ui: &mut egui::Ui, s: &mut AppState, l: &mut Local) {
    let k = &mut l.picker;
    let hint = "Search parts";
    let edit = egui::TextEdit::singleline(&mut k.query).hint_text(hint);
    let r = ui.add_sized([ui.available_width(), cc_look::Tokens::CONTROL], edit);
    if !k.open {
        k.open = true;
        r.request_focus();
    }
    let key = (k.query.clone(), s.session.revision());
    if k.found.as_ref() != Some(&key) {
        let v = s.run("library.search", json!({"query": k.query}));
        k.rows = Arc::new(part_rows(&v.unwrap_or_default()));
        k.found = Some(key);
    }
    let rows = k.rows.clone();
    let mut chosen = match tree::browser(ui, &format!("Parts: {}", rows.len()), &rows) {
        Some(tree::Event::Select(id)) => Some(id),
        _ => None,
    };
    if r.lost_focus() {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            set_tool(s, "select");
        } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            chosen = rows.first().map(|x| x.id.clone());
        }
    }
    if let Some(id) = chosen {
        pick(s, &id);
    }
}
fn part_rows(v: &Value) -> Vec<Row> {
    let parts = v["parts"].as_array().map(Vec::as_slice).unwrap_or_default();
    let row = |x: &Value| {
        let pins = x["pins"].as_u64().unwrap_or_default();
        Some(Row {
            id: x["id"].as_str()?.into(),
            label: format!("{} ({pins} pins)", x["name"].as_str()?),
            icon: "part".into(),
            depth: 0,
            open: None,
            visible: None,
            selected: false,
        })
    };
    parts.iter().filter_map(row).collect()
}
/// `id` is a part id of the project, or the name of a built-in part.
fn pick(s: &mut AppState, id: &str) {
    let own = PartId::try_from(id.to_string()).ok().and_then(|id| {
        let part = s.session.project().parts.get(&id)?.clone();
        Some((id, part))
    });
    match own {
        Some((id, part)) => place(s, id, part),
        None => {
            action(s, &format!("place:{id}"));
        }
    }
}

/// Name for the sheet or port that the next clicks place.
fn name_panel(ui: &mut egui::Ui, s: &mut AppState) {
    let (icon, title, how) = if s.schematic.tool == "sheet" {
        ("sheet", "Add sheet", "Click two corners")
    } else {
        ("port", "Add port", "Click the edge of a sheet")
    };
    let act = cc_ui::forms::tool_panel(ui, icon, title, |ui| {
        cc_ui::forms::text_row(ui, "Name", &mut s.schematic.name);
        cc_ui::forms::info_row(ui, "Place", how);
    });
    if matches!(act, Some(Action::Cancel | Action::Done)) {
        set_tool(s, "select");
    }
}
/// Name and ports of the selected child sheet.
fn sheet_form(ui: &mut egui::Ui, s: &mut AppState, l: &mut Local, id: SheetId) {
    let p = s.session.project().clone();
    let Some(child) = p.sheets.get(&id) else {
        return;
    };
    let ports = p
        .sheets
        .get(&s.schematic.sheet)
        .and_then(|x| x.children.iter().find(|c| c.sheet == id))
        .map_or(&[][..], |c| &c.ports);
    let (item, revision) = (
        Some(Item::Sheet(s.schematic.sheet, id)),
        s.session.revision(),
    );
    if l.form.item != item || l.form.revision != revision {
        l.form = Form {
            item,
            revision,
            net: child.name.clone(),
            ..Form::default()
        };
    }
    let (mut enter, mut gone) = (false, None);
    let f = &mut l.form;
    let act = cc_ui::forms::tool_panel(ui, "sheet", &child.name, |ui| {
        cc_ui::forms::text_row(ui, "Name", &mut f.net);
        enter = ui.button("Open sheet").clicked();
        for (name, _) in ports {
            ui.horizontal(|ui| {
                ui.label(name);
                if ui.button("Delete port").clicked() {
                    gone = Some(name.clone());
                }
            });
        }
    });
    if let Some(name) = gone {
        s.run("schematic.port_delete", json!({"sheet": id, "name": name}));
        return;
    }
    if enter {
        go_to(s, id);
        return;
    }
    let Some(act) = act else { return };
    let name = std::mem::take(&mut l.form).net;
    if act != Action::Cancel && name.trim() != child.name {
        let q = json!({"sheet": id, "name": name.trim()});
        if s.run("schematic.sheet_set", q).is_none() {
            return;
        }
    }
    if act != Action::Apply {
        s.schematic.selected.clear();
    }
}
fn wire_form(ui: &mut egui::Ui, s: &mut AppState, l: &mut Local, d: &Derived, id: WireId) {
    let sheet = s.schematic.sheet;
    let Some(wires) = d.project.sheets.get(&sheet).map(|x| &x.wires) else {
        return;
    };
    let Some(net) = d.nets.iter().find(|n| n.wires.contains(&(sheet, id))) else {
        return;
    };
    // The label may sit on another wire of the same net.
    let on_sheet = net.wires.iter().filter(|w| w.0 == sheet).map(|w| w.1);
    let label = std::iter::once(id)
        .chain(on_sheet)
        .find_map(|w| Some((w, wires.get(&w)?.net_name.clone()?)));
    let (wire, old) = label.unwrap_or((id, String::new()));
    let (item, revision) = (Some(Item::Wire(sheet, id)), s.session.revision());
    if l.form.item != item || l.form.revision != revision {
        l.form = Form {
            item,
            revision,
            net: old.clone(),
            ..Form::default()
        };
    }
    let f = &mut l.form;
    let act = cc_ui::forms::tool_panel(ui, "net", &net.name.0, |ui| {
        cc_ui::forms::text_row(ui, "Net name", &mut f.net);
        cc_ui::forms::info_row(ui, "Pins", &net.pins.len().to_string());
    });
    let Some(act) = act else { return };
    let name = std::mem::take(&mut l.form).net;
    if act != Action::Cancel && name.trim() != old {
        let p = json!({"sheet": sheet, "wire": wire, "name": name.trim()});
        if s.run("net.rename", p).is_none() {
            return;
        }
    }
    if act != Action::Apply {
        s.schematic.selected.clear();
    }
}
fn form(ui: &mut egui::Ui, s: &mut AppState, l: &mut Local, id: SymbolId) {
    let revision = s.session.revision();
    let project = s.session.project().clone();
    let Some(y) = project
        .sheets
        .get(&s.schematic.sheet)
        .and_then(|x| x.symbols.get(&id))
    else {
        return;
    };
    let value = y.fields.get("value").cloned().unwrap_or_default();
    let item = Some(Item::Symbol(s.schematic.sheet, id));
    if l.form.item != item || l.form.revision != revision {
        l.form = Form {
            item,
            revision,
            designator: y.designator.clone(),
            value: value.clone(),
            part: project
                .parts
                .get(&y.part)
                .map_or_else(String::new, |p| p.name.clone()),
            net: String::new(),
        };
    }
    let f = &mut l.form;
    let act = cc_ui::forms::tool_panel(ui, "part", &y.designator, |ui| {
        cc_ui::forms::text_row(ui, "Designator", &mut f.designator);
        cc_ui::forms::text_row(ui, "Value", &mut f.value);
        cc_ui::forms::info_row(ui, "Part", &f.part);
    });
    let Some(act) = act else { return };
    if act == Action::Cancel {
        l.form = Form::default();
        s.schematic.selected.clear();
        return;
    }
    let edits: Vec<(String, Value)> = [
        ("designator", &f.designator, &y.designator),
        ("value", &f.value, &value),
    ]
    .into_iter()
    .filter(|(_, new, old)| new != old)
    .map(|(key, new, _)| {
        let p = json!({"id": id, "key": key, "value": new});
        ("schematic.set_field".to_string(), p)
    })
    .collect();
    if !edits.is_empty() && s.batch(&edits).is_none() {
        return;
    }
    if act == Action::Done {
        s.schematic.selected.clear();
    }
}

/// The canvas, Browser, tool panel and bottom strip.
pub fn show(ui: &mut egui::Ui, s: &mut AppState) {
    let key = egui::Id::unique("schematic.local");
    let mut l: Local = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    keys(ui, s);
    let p = s.session.project().clone();
    if !p.sheets.contains_key(&s.schematic.sheet) {
        go_to(s, p.root);
    }
    s.schematic.grid_off = !s.prefs.schematic_grid;
    let derived = match &l.derived {
        Some(d) if Arc::ptr_eq(&d.project, &p) => d.clone(),
        _ => {
            s.schematic.selected.retain(|i| exists(&p, i));
            let mut findings = cc_net::erc(&p);
            findings.sort_by_key(|f| std::cmp::Reverse(f.severity));
            Arc::new(Derived {
                project: p.clone(),
                nets: cc_net::extract(&p).0,
                findings,
            })
        }
    };
    l.derived = Some(derived.clone());

    let full = ui.available_rect_before_wrap();
    let mut canvas = full;
    canvas.max.y = (full.max.y - cc_ui::shell::STRIP).max(full.min.y);
    let strip = egui::Rect::from_min_max(canvas.left_bottom(), full.max);
    let sheet = s.schematic.sheet;
    let events = ui
        .scope_builder(egui::UiBuilder::new().max_rect(canvas), |ui| {
            cc_canvas::schematic::show(ui, &p, sheet, &mut s.schematic)
        })
        .inner;
    for e in events {
        handle(s, sheet, e);
    }

    let t = cc_look::Tokens::get(ui.ctx());
    let count = |v| derived.findings.iter().filter(|f| f.severity == v).count();
    let (errors, warnings) = (count(Severity::Error), count(Severity::Warning));
    let color = match (errors, warnings) {
        (0, 0) => t.success,
        (0, _) => t.warning,
        _ => t.error,
    };
    let pill = format!("ERC: {errors} errors, {warnings} warnings");
    if cc_ui::shell::status_pills(ui, canvas, &[(pill, color)]).is_some() {
        action(s, "erc.run");
    }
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

    let rows = rows(&p, &derived, &l, &s.schematic);
    let picked = egui::Area::new(ui.scope_id().with("browser"))
        .fixed_pos(canvas.min + egui::vec2(12.0, 12.0))
        .show(ui.ctx(), |ui| {
            ui.set_max_size(egui::vec2(230.0, canvas.height() - 24.0));
            tree::browser(ui, "Browser", &rows)
        })
        .inner;
    if let Some(e) = picked {
        browse(s, &mut l, &derived, e);
    }
    let sheet = s.schematic.sheet;
    let symbol = match symbols(&s.schematic.selected)[..] {
        [id] => Some(id),
        _ => None,
    };
    let wire = s.schematic.selected.iter().find_map(|i| match i {
        Item::Wire(sh, id) if *sh == sheet => Some(*id),
        _ => None,
    });
    let tool = s.schematic.tool.clone();
    l.picker.open &= tool == "part";
    egui::Area::new(ui.scope_id().with("panel"))
        .pivot(egui::Align2::RIGHT_TOP)
        .fixed_pos(canvas.right_top() + egui::vec2(-12.0, 12.0))
        .show(ui.ctx(), |ui| {
            ui.set_max_size(egui::vec2(270.0, canvas.height() - 24.0));
            match (tool.as_str(), symbol, wire) {
                ("part", ..) => picker(ui, s, &mut l),
                ("sheet" | "port", ..) => name_panel(ui, s),
                (_, Some(id), _) => form(ui, s, &mut l, id),
                (_, None, Some(id)) => wire_form(ui, s, &mut l, &derived, id),
                _ => {
                    if let [Item::Sheet(sh, id)] = s.schematic.selected[..]
                        && sh == sheet
                    {
                        sheet_form(ui, s, &mut l, id);
                    }
                }
            }
        });
    if s.schematic.findings {
        let rows = finding_rows(&derived.findings);
        let title = format!("ERC findings: {}", rows.len());
        let picked = egui::Area::new(ui.scope_id().with("findings"))
            .pivot(egui::Align2::RIGHT_BOTTOM)
            .fixed_pos(canvas.right_bottom() - egui::vec2(12.0, 12.0))
            .show(ui.ctx(), |ui| {
                ui.set_max_size(egui::vec2(400.0, canvas.height() * 0.4));
                tree::browser(ui, &title, &rows)
            })
            .inner;
        if let Some(tree::Event::Select(i)) = picked
            && let Some(f) = i.parse().ok().and_then(|i: usize| derived.findings.get(i))
        {
            reveal(s, &derived, f);
        }
    }

    let sheets = hierarchy(&p);
    let cells: Vec<_> = sheets
        .iter()
        .map(|(id, depth)| {
            let name = p.sheets.get(id).map_or("", |x| x.name.as_str());
            (format!("{}{name}", "\u{203a} ".repeat(*depth)), None)
        })
        .collect();
    let old = sheets.iter().position(|x| x.0 == s.schematic.sheet);
    let old = old.unwrap_or(0);
    let mut now = old;
    ui.scope_builder(egui::UiBuilder::new().max_rect(strip), |ui| {
        cc_ui::shell::bottom_strip(ui, "Sheets", &cells, &mut now);
    });
    if now != old
        && let Some((id, _)) = sheets.get(now)
    {
        go_to(s, *id);
    }
    ui.data_mut(|d| d.insert_temp(key, l));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_project_draws_and_tools_switch() {
        let mut s = AppState::new(cc_engine::Session::new(Project::default()));
        assert!(action(&mut s, "tool.wire") && s.schematic.tool == "wire");
        assert!(!action(&mut s, "no.such"));
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |ui| show(ui, &mut s))
            .textures_delta
            .clear();
        assert!(action(&mut s, "place:R"));
        ctx.run_ui(egui::RawInput::default(), |ui| show(ui, &mut s))
            .textures_delta
            .clear();
    }
    #[test]
    fn placed_parts_reach_the_project() {
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        let root = s.session.project().root;
        let count = |s: &AppState| s.session.project().sheets[&root].symbols.len();
        let before = count(&s);
        for (i, n) in PARTS.iter().enumerate() {
            action(&mut s, &format!("place:{n}"));
            let at = Pt::new(1_270_000 * (100 + 10 * i as i64), 0);
            let part = s.schematic.ghost.unwrap();
            let rot = Angle(0);
            handle(&mut s, root, Event::Place { part, at, rot });
        }
        assert_eq!(count(&s), before + PARTS.len(), "{:?}", s.notice);
    }
    #[test]
    fn ids_go_out_as_hex() {
        assert_eq!(json!({"id": SymbolId(10)})["id"], format!("{:032x}", 10));
    }
    /// Returns the texts drawn and their centers.
    fn frame(
        ctx: &egui::Context,
        s: &mut AppState,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Pos2)> {
        let size = egui::vec2(1200.0, 800.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| show(ui, s));
        out.textures_delta.clear();
        let text = |c: egui::epaint::ClippedShape| match c.shape {
            egui::Shape::Text(t) => Some((
                t.galley.text().to_string(),
                t.visual_bounding_rect().center(),
            )),
            _ => None,
        };
        out.shapes.into_iter().filter_map(text).collect()
    }
    #[test]
    fn sheets_and_marks_go_to_the_shown_sheet() {
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        let ctx = egui::Context::default();
        frame(&ctx, &mut s, vec![]);
        let root = s.schematic.sheet;
        assert!(!s.schematic.grid_off && root == s.session.project().root);
        let (at, size) = (Pt::new(0, 38_100_000), Pt::new(25_400_000, 12_700_000));
        action(&mut s, "tool.sheet");
        assert_eq!(s.schematic.name, "Sheet 2");
        handle(&mut s, root, Event::Sheet { at, size });
        let child = s.session.project().sheets[&root].children[0].clone();
        assert_eq!((child.at, child.size), (at, size), "{:?}", s.notice);
        assert_eq!(s.schematic.tool, "select");

        action(&mut s, "tool.port");
        let port = Event::Port {
            sheet: child.sheet,
            at,
        };
        handle(&mut s, root, port.clone());
        assert!(s.notice.take().unwrap().contains("name"));
        s.schematic.name = "out".into();
        handle(&mut s, root, port);
        let ports = &s.session.project().sheets[&root].children[0].ports;
        assert_eq!(*ports, [("out".to_string(), at)]);

        handle(&mut s, root, Event::Enter(child.sheet));
        s.prefs.schematic_grid = false;
        frame(&ctx, &mut s, vec![]);
        assert!(s.schematic.grid_off && s.schematic.sheet == child.sheet);
        handle(&mut s, child.sheet, Event::NoConnect(at));
        handle(&mut s, child.sheet, Event::WireDone(vec![at, at + size]));
        let inner = &s.session.project().sheets[&child.sheet];
        assert_eq!((inner.no_connects.len(), inner.wires.len()), (1, 1));
        let p = s.session.project().clone();
        assert_eq!(hierarchy(&p), [(root, 0), (child.sheet, 1)]);
        action(&mut s, "sheet.up");
        assert_eq!(s.schematic.sheet, root);
        assert!(parent(&p, root).is_none());

        s.schematic.selected = vec![Item::Sheet(root, child.sheet)];
        action(&mut s, "delete");
        assert_eq!(s.session.project().sheets.len(), 1, "{:?}", s.notice);
    }
    #[test]
    fn hierarchy_survives_cycles_and_lost_sheets() {
        let mut p = Project {
            root: SheetId(1),
            ..Default::default()
        };
        let link = |sheet| SheetRef {
            sheet: SheetId(sheet),
            at: Pt::default(),
            size: Pt::default(),
            ports: vec![],
        };
        for (id, children) in [(1, vec![2, 9]), (2, vec![1, 2]), (3, vec![])] {
            let sheet = Sheet {
                children: children.into_iter().map(link).collect(),
                ..Default::default()
            };
            p.sheets.insert(SheetId(id), sheet);
        }
        let want = [(SheetId(1), 0), (SheetId(2), 1), (SheetId(3), 0)];
        assert_eq!(hierarchy(&p), want);
    }
    #[test]
    fn finding_is_selected_and_centred_on_its_sheet() {
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        let root = s.session.project().root;
        let sheet = json!({"name": "A", "at": {"x": 0, "y": 90_000_000}});
        s.run("schematic.sheet_add", sheet).unwrap();
        let child = s.session.project().sheets[&root].children[0].sheet;
        let at = Pt::new(12_700_000, 25_400_000);
        let part = json!({"part": "R", "at": at, "sheet": child});
        let id = s.run("schematic.place", part).unwrap()["id"].clone();
        let ctx = egui::Context::default();
        action(&mut s, "erc.run");
        frame(&ctx, &mut s, vec![]);
        assert!(s.schematic.findings && s.schematic.sheet == root);
        let project = s.session.project().clone();
        let d = Derived {
            nets: cc_net::extract(&project).0,
            findings: cc_net::erc(&project),
            project,
        };
        let id: SymbolId = serde_json::from_value(id).unwrap();
        let item = Item::Symbol(child, id);
        let f = d.findings.iter().find(|f| f.subjects.contains(&item));
        reveal(&mut s, &d, f.unwrap());
        assert_eq!(s.schematic.sheet, child);
        assert!(s.schematic.selected.contains(&item));
        assert_eq!(s.schematic.view.center.0, at.x.0 as f64);
        let view = s.schematic.view;
        frame(&ctx, &mut s, vec![]);
        assert_eq!(s.schematic.view, view);
        action(&mut s, "erc.run");
        assert!(!s.schematic.findings);
    }
    #[test]
    fn picker_places_built_in_and_project_parts() {
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        let ctx = egui::Context::default();
        action(&mut s, "tool.part");
        for _ in 0..2 {
            frame(&ctx, &mut s, vec![]);
        }
        frame(&ctx, &mut s, vec![egui::Event::Text("opa".into())]);
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut s, vec![enter]);
        assert_eq!(s.schematic.tool, "place");
        assert_eq!(s.schematic.ghost_part.as_ref().unwrap().name, "OPAMP");
        let place = |s: &mut AppState, x| {
            let part = s.schematic.ghost.unwrap();
            let (at, rot) = (Pt::new(x, 90_000_000), Angle(0));
            let root = s.session.project().root;
            handle(s, root, Event::Place { part, at, rot });
            assert_eq!(s.notice, None);
        };
        place(&mut s, 0);
        let v = s.run("library.search", json!({"query": "OPAMP"})).unwrap();
        let id = v["parts"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(id.len(), 32);
        pick(&mut s, &id);
        place(&mut s, 50_800_000);
        let p = s.session.project();
        let used = p.sheets[&p.root].symbols.values();
        assert_eq!(used.filter(|y| p.parts[&y.part].name == "OPAMP").count(), 2);
    }
    /// The wire panel opens for a selected wire and its button renames the net.
    #[test]
    fn wire_panel_renames_the_net() {
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        let ctx = egui::Context::default();
        frame(&ctx, &mut s, vec![]);
        let root = s.schematic.sheet;
        // Wire 3 has no label itself; the label of its net is on wire 2.
        s.schematic.selected = vec![Item::Wire(root, WireId(3))];
        frame(&ctx, &mut s, vec![]);
        let key = egui::Id::unique("schematic.local");
        let mut l: Local = ctx.data(|d| d.get_temp(key)).unwrap();
        assert_eq!(l.form.net, "out");
        l.form.net = "sense".into();
        ctx.data_mut(|d| d.insert_temp(key, l));
        let texts = frame(&ctx, &mut s, vec![]);
        let pos = texts.iter().find(|t| t.0 == "Done").unwrap().1;
        for pressed in [true, false] {
            let button = egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(&ctx, &mut s, vec![egui::Event::PointerMoved(pos), button]);
        }
        let name = |n| {
            s.session.project().sheets[&root].wires[&WireId(n)]
                .net_name
                .clone()
        };
        assert_eq!(name(2).as_deref(), Some("sense"), "{:?}", s.notice);
        assert_eq!(name(3), None);
        assert!(s.schematic.selected.is_empty());
    }
}
