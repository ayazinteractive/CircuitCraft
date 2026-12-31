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
    symbol: SymbolId,
    revision: u64,
    designator: String,
    value: String,
    part: String,
}
/// View state kept in egui memory between frames.
#[derive(Clone, Default)]
struct Local {
    derived: Option<Arc<Derived>>,
    sheet: SheetId,
    closed: BTreeSet<String>,
    form: Form,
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
    let mut place = vec![
        button("tool.select", "Select", "select", true, c.tool == "select"),
        button("tool.wire", "Wire", "wire", true, c.tool == "wire"),
    ];
    place.extend(PARTS.map(|n| {
        let active = c.tool == "place" && c.ghost == Some(ghost_id(n));
        button(&format!("place:{n}"), n, "part", true, active)
    }));
    let symbol = !symbols(&c.selected).is_empty();
    vec![
        Tab {
            title: "Draw".into(),
            sections: vec![
                section("Place", place),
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
                    button("erc.run", "Run ERC", "erc", true, false),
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
        "tool.select" | "tool.wire" => set_tool(s, id.trim_start_matches("tool.")),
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
        "erc.run" | "net.list" | "board.update_from_schematic" => {
            if let Some(v) = s.run(id, json!({})) {
                s.notice = Some(summary(id, &v));
            }
        }
        _ => match id.strip_prefix("place:") {
            Some(name) => {
                set_tool(s, "place");
                s.schematic.ghost = Some(ghost_id(name));
                s.schematic.ghost_rot = Angle(0);
            }
            None => return false,
        },
    }
    true
}
fn summary(id: &str, v: &Value) -> String {
    let (key, what) = match id {
        "erc.run" => ("findings", "ERC findings"),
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
}
/// A library part has no id in the project, so the ghost's id is made from its name (PARTS names fit in 16 bytes).
fn ghost_id(name: &str) -> PartId {
    PartId(name.bytes().fold(0, |a, b| (a << 8) | u128::from(b)))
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
            if let Some(name) = PARTS.iter().find(|n| ghost_id(n) == part) {
                s.run(
                    "schematic.place",
                    json!({"part": name, "at": at, "rot": rot, "sheet": sheet}),
                );
            }
        }
    }
}
fn keys(ui: &egui::Ui, s: &mut AppState) {
    if ui.ctx().egui_wants_keyboard_input() {
        return;
    }
    use egui::Key;
    let hit = |k| ui.input(|i| i.key_pressed(k) && !i.modifiers.any());
    if hit(Key::W) {
        set_tool(s, "wire");
    }
    if hit(Key::Escape) {
        set_tool(s, "select");
    }
    if hit(Key::R) {
        if s.schematic.tool != "place" {
            action(s, "rotate"); // while placing, the canvas rotates the ghost
        }
    }
    if hit(Key::X) {
        action(s, "mirror");
    }
    if hit(Key::Delete) || hit(Key::Backspace) {
        action(s, "delete");
    }
    if hit(Key::F) {
        s.schematic.fitted = false;
    }
}

fn rows(p: &Project, d: &Derived, l: &Local, selected: &[Item]) -> Vec<Row> {
    let mut out = Vec::new();
    let mut group = |id: &str, label: &str, icon: &str, items: Vec<(String, String, bool)>| {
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
            out.extend(items.into_iter().map(|(i, n, sel)| row(i, n, 1, None, sel)));
        }
    };
    let sheets = p.sheets.iter();
    group(
        "g:sheets",
        "Sheets",
        "sheet",
        sheets
            .map(|(id, s)| {
                (
                    format!("sheet:{}", String::from(*id)),
                    s.name.clone(),
                    *id == l.sheet,
                )
            })
            .collect(),
    );
    let mut parts: Vec<_> = p
        .sheets
        .get(&l.sheet)
        .into_iter()
        .flat_map(|s| &s.symbols)
        .map(|(id, y)| {
            let value = y.fields.get("value").map_or("", String::as_str);
            (
                format!("sym:{}", String::from(*id)),
                format!("{} {value}", y.designator).trim_end().to_string(),
                selected.contains(&Item::Symbol(l.sheet, *id)),
            )
        })
        .collect();
    parts.sort_by(|a, b| a.1.cmp(&b.1));
    group("g:parts", "Components", "part", parts);
    let nets = d.nets.iter().map(|n| {
        let sel = selected.contains(&Item::Net(n.name.clone()));
        (format!("net:{}", n.name.0), n.name.0.clone(), sel)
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
                go_to(s, l, id);
            }
        }
        Some(("sym", h)) => {
            if let Ok(id) = SymbolId::try_from(h.to_string()) {
                s.schematic.selected = vec![Item::Symbol(l.sheet, id)];
            }
        }
        Some(("net", name)) => {
            s.schematic.selected = vec![Item::Net(NetName(name.into()))];
            if let Some(n) = d.nets.iter().find(|n| n.name.0 == name) {
                let wires = n.wires.iter().map(|(sh, w)| Item::Wire(*sh, *w));
                s.schematic.selected.extend(wires);
            }
        }
        _ => {}
    }
}
fn go_to(s: &mut AppState, l: &mut Local, id: SheetId) {
    l.sheet = id;
    s.schematic.selected.clear();
    s.schematic.draft.clear();
    s.schematic.fitted = false;
}

fn form(ui: &mut egui::Ui, s: &mut AppState, l: &mut Local, id: SymbolId) {
    let revision = s.session.revision();
    let project = s.session.project().clone();
    let Some(y) = project
        .sheets
        .get(&l.sheet)
        .and_then(|x| x.symbols.get(&id))
    else {
        return;
    };
    let value = y.fields.get("value").cloned().unwrap_or_default();
    if l.form.symbol != id || l.form.revision != revision {
        l.form = Form {
            symbol: id,
            revision,
            designator: y.designator.clone(),
            value: value.clone(),
            part: project
                .parts
                .get(&y.part)
                .map_or_else(String::new, |p| p.name.clone()),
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
    if !edits.is_empty()
        && let Err(e) = s.session.batch(&edits)
    {
        s.notice = Some(e.message);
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
    if !p.sheets.contains_key(&l.sheet) {
        go_to(s, &mut l, p.root);
    }
    let derived = match &l.derived {
        Some(d) if Arc::ptr_eq(&d.project, &p) => d.clone(),
        _ => {
            s.schematic.selected.retain(|i| exists(&p, i));
            Arc::new(Derived {
                project: p.clone(),
                nets: cc_net::extract(&p).0,
                findings: cc_net::erc(&p),
            })
        }
    };
    l.derived = Some(derived.clone());

    let full = ui.available_rect_before_wrap();
    let mut canvas = full;
    canvas.max.y = (full.max.y - cc_ui::shell::STRIP).max(full.min.y);
    let strip = egui::Rect::from_min_max(canvas.left_bottom(), full.max);
    let sheet = l.sheet;
    let mut drawn = p.clone();
    if let Some(id) = s.schematic.ghost
        && let Some(name) = PARTS.iter().find(|n| ghost_id(n) == id)
        && let Some(part) = samples::parts().into_iter().find(|x| x.name == *name)
    {
        Arc::make_mut(&mut drawn).parts.insert(id, part);
    }
    let events = ui
        .scope_builder(egui::UiBuilder::new().max_rect(canvas), |ui| {
            cc_canvas::schematic::show(ui, &drawn, sheet, &mut s.schematic)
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

    let rows = rows(&p, &derived, &l, &s.schematic.selected);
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
    if let [id] = symbols(&s.schematic.selected)[..] {
        egui::Area::new(ui.scope_id().with("panel"))
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(canvas.right_top() + egui::vec2(-12.0, 12.0))
            .show(ui.ctx(), |ui| {
                ui.set_max_size(egui::vec2(270.0, canvas.height() - 24.0));
                form(ui, s, &mut l, id);
            });
    }

    let ids: Vec<_> = p.sheets.keys().copied().collect();
    let cells: Vec<_> = p.sheets.values().map(|x| (x.name.clone(), None)).collect();
    let old = ids.iter().position(|i| *i == l.sheet).unwrap_or(0);
    let mut now = old;
    ui.scope_builder(egui::UiBuilder::new().max_rect(strip), |ui| {
        cc_ui::shell::bottom_strip(ui, "Sheets", &cells, &mut now);
    });
    if now != old
        && let Some(id) = ids.get(now)
    {
        go_to(s, &mut l, *id);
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
            assert!(samples::parts().iter().any(|x| x.name == *n), "{n}");
            let at = Pt::new(1_270_000 * (100 + 10 * i as i64), 0);
            let part = ghost_id(n);
            let rot = Angle(0);
            handle(&mut s, root, Event::Place { part, at, rot });
        }
        assert_eq!(count(&s), before + PARTS.len(), "{:?}", s.notice);
    }
    #[test]
    fn ids_go_out_as_hex() {
        assert_eq!(json!({"id": SymbolId(10)})["id"], format!("{:032x}", 10));
    }
}
