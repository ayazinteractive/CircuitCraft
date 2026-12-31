//! Left dock: sheets, components and nets, or the findings of the rule check.
use super::{Derived, Local, action, exists, go_to, with_wires};
use crate::state::AppState;
use cc_canvas::schematic::hierarchy;
use cc_look::Tokens;
use cc_model::*;
use cc_ui::shell::Tone;
use cc_ui::tree::{self, Row};
use cc_ui::{dock, forms};
use egui::{Sense, Ui};
use std::collections::BTreeSet;
use std::sync::Arc;

/// Findings drawn at once; more than this nobody reads, and each is laid out every frame.
const FINDINGS: usize = 200;

/// Id, label, icon, depth and whether it is selected.
type Line = (String, String, &'static str, usize, bool);
/// What the rows were made from.
#[derive(Clone, PartialEq)]
struct Key {
    sheet: SheetId,
    selected: Vec<Item>,
    filter: String,
    closed: BTreeSet<String>,
}
#[derive(Default)]
pub(super) struct Browser {
    filter: String,
    closed: BTreeSet<String>,
    made: Option<(Key, Arc<Project>)>,
    rows: Vec<Row>,
}

/// The two tabs of the left dock.
pub(super) fn switch(ui: &mut Ui, l: &mut Local) {
    let mut now = usize::from(l.library);
    if dock::tabs(ui, &["Project", "Library"], &mut now) {
        l.library = now == 1;
        if l.library {
            dock::focus_filter(ui.ctx());
        }
    }
}
pub(super) fn rows(
    p: &Project,
    d: &Derived,
    c: &cc_canvas::schematic::State,
    filter: &str,
    closed: &BTreeSet<String>,
) -> Vec<Row> {
    let selected: BTreeSet<&Item> = c.selected.iter().collect();
    let filter = filter.trim().to_lowercase();
    let mut out = Vec::new();
    let mut group = |id: &str, label: &str, icon: &'static str, items: Vec<Line>| {
        let hit = |x: &Line| x.1.to_lowercase().contains(&filter);
        let items: Vec<_> = items.into_iter().filter(hit).collect();
        if items.is_empty() && !filter.is_empty() {
            return;
        }
        // A search looks into closed groups too.
        let open = !filter.is_empty() || !closed.contains(id);
        let row = |id, label, icon: &str, depth, open, selected| Row {
            id,
            label,
            icon: icon.into(),
            depth,
            open,
            visible: None,
            selected,
        };
        let title = format!("{label} ({})", items.len());
        out.push(row(id.into(), title, icon, 0, Some(open), false));
        if open {
            let inner = items.into_iter();
            out.extend(inner.map(|(i, n, icon, depth, sel)| row(i, n, icon, 1 + depth, None, sel)));
        }
    };
    let sheets = hierarchy(p).into_iter().filter_map(|(id, depth)| {
        let name = p.sheets.get(&id)?.name.clone();
        Some((
            format!("sheet:{}", String::from(id)),
            name,
            "sheet",
            depth,
            id == c.sheet,
        ))
    });
    group("g:sheets", "Sheets", "sheet", sheets.collect());
    let shown = p.sheets.get(&c.sheet);
    let mut parts: Vec<_> = shown
        .into_iter()
        .flat_map(|s| &s.symbols)
        .filter(|(_, y)| is_component(p, y))
        .map(|(id, y)| {
            let value = y.fields.get("value").map_or("", String::as_str);
            let sel = selected.contains(&Item::Symbol(c.sheet, *id));
            let label = format!("{}  {value}", y.designator).trim_end().to_string();
            // R2 before R10.
            let order = (
                stem(&y.designator),
                y.designator.len(),
                y.designator.clone(),
            );
            (
                order,
                (
                    format!("sym:{}", String::from(*id)),
                    label,
                    kind(&y.designator),
                    0,
                    sel,
                ),
            )
        })
        .collect();
    parts.sort_by(|a, b| a.0.cmp(&b.0));
    let parts = parts.into_iter().map(|x| x.1).collect();
    group("g:parts", "Components", "component", parts);
    // An open pin is a net of its own to the rule check, but not to a person.
    let joined = |n: &&cc_net::Net| !n.wires.is_empty() || n.pins.len() > 1;
    let nets = d.nets.iter().filter(joined).map(|n| {
        let sel = selected.contains(&Item::Net(n.name.clone()));
        (format!("net:{}", n.name.0), net_label(n), "net", 0, sel)
    });
    group("g:nets", "Nets", "net", nets.collect());
    out
}
/// SPICE calls ground "0"; everybody else calls it GND.
pub(super) fn net_label(n: &cc_net::Net) -> String {
    match n.name.0.as_str() {
        "0" => "GND (0)".into(),
        name => name.into(),
    }
}
/// Power symbols are only names of nets.
pub(super) fn is_component(p: &Project, y: &Symbol) -> bool {
    p.parts
        .get(&y.part)
        .is_none_or(|x| !x.prefix.starts_with('#'))
}
fn kind(designator: &str) -> &'static str {
    match stem(designator).as_str() {
        "R" => "resistor",
        "C" => "capacitor",
        "L" => "inductor",
        "D" => "diode",
        "Q" => "transistor",
        "U" => "ic",
        _ => "component",
    }
}
fn stem(designator: &str) -> String {
    let end = designator.trim_end_matches(|c: char| c.is_ascii_digit());
    end.to_string()
}
pub(super) fn show(ui: &mut Ui, s: &mut AppState, l: &mut Local, d: &Derived) {
    let b = &mut l.browser;
    dock::filter(ui, "Filter sheets, parts and nets", &mut b.filter);
    let key = Key {
        sheet: s.schematic.sheet,
        selected: s.schematic.selected.clone(),
        filter: b.filter.clone(),
        closed: b.closed.clone(),
    };
    let fresh = |m: &(Key, Arc<Project>)| m.0 == key && Arc::ptr_eq(&m.1, &d.project);
    if !b.made.as_ref().is_some_and(fresh) {
        b.rows = rows(&d.project, d, &s.schematic, &b.filter, &b.closed);
        b.made = Some((key, d.project.clone()));
    }
    if b.rows.is_empty() {
        let text = format!("Nothing here is called \"{}\".", b.filter.trim());
        if dock::empty(ui, &text, Some("Clear the filter")) {
            b.filter.clear();
        }
        return;
    }
    if let Some(e) = tree::list(ui, &b.rows) {
        browse(s, b, d, e);
    }
}
pub(super) fn browse(s: &mut AppState, b: &mut Browser, d: &Derived, e: tree::Event) {
    let (tree::Event::Toggle(id) | tree::Event::Select(id)) = e else {
        return;
    };
    match id.split_once(':') {
        Some(("g", _)) => {
            if !b.closed.remove(&id) {
                b.closed.insert(id);
            }
        }
        Some(("sheet", h)) => {
            if let Ok(id) = SheetId::try_from(h.to_string()) {
                go_to(s, id);
            }
        }
        Some(("sym", h)) => {
            if let Ok(id) = SymbolId::try_from(h.to_string()) {
                select_symbol(s, &d.project, s.schematic.sheet, id);
            }
        }
        Some(("net", name)) => {
            s.schematic.selected = with_wires(d, vec![Item::Net(NetName(name.into()))]);
        }
        _ => {}
    }
}
/// Selects a symbol, on its sheet, and moves it into view if it is outside.
pub(super) fn select_symbol(s: &mut AppState, p: &Project, sheet: SheetId, id: SymbolId) {
    let Some(y) = p.sheets.get(&sheet).and_then(|x| x.symbols.get(&id)) else {
        return;
    };
    if sheet != s.schematic.sheet {
        go_to(s, sheet);
    }
    s.schematic.selected = vec![Item::Symbol(sheet, id)];
    s.schematic.reveal = Some(y.at);
}

/// Opens the finding's sheet, selects what it is about and puts it in the middle of the canvas.
pub(super) fn reveal(s: &mut AppState, d: &Derived, f: &Finding) {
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
        s.schematic.show_at(at);
    }
}
pub(super) fn findings(ui: &mut Ui, s: &mut AppState, d: &Derived) {
    dock::title(ui, "Rule check", Some(d.findings.len()));
    let mut back = false;
    if d.findings.is_empty() {
        back = dock::empty(
            ui,
            "No problems found on any sheet.",
            Some("Back to the project"),
        );
    } else {
        egui::ScrollArea::vertical()
            .id_salt("findings")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, f) in d.findings.iter().take(FINDINGS).enumerate() {
                    finding(ui, s, d, i, f);
                }
                let more = d.findings.len().saturating_sub(FINDINGS);
                if more > 0 {
                    dock::empty(ui, &format!("{more} more; fix some of these first."), None);
                }
            });
    }
    s.schematic.findings &= !back;
}
fn finding(ui: &mut Ui, s: &mut AppState, d: &Derived, i: usize, f: &Finding) {
    let tone = match f.severity {
        Severity::Error => Tone::Error,
        Severity::Warning => Tone::Warning,
        Severity::Info => Tone::Plain,
    };
    let behind = ui.painter().add(egui::Shape::Noop);
    let r = ui.scope(|ui| {
        // The text must not take the click from its row.
        ui.style_mut().interaction.selectable_labels = false;
        dock::note(ui, tone, &f.message);
    });
    let mut rect = r.response.rect;
    rect.max.x = ui.max_rect().right();
    let hit = ui.interact(rect, ui.scope_id().with(("finding", i)), Sense::click());
    hit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, &f.message));
    if hit.hovered() || hit.has_focus() {
        let fill = Tokens::get(ui.ctx()).hover;
        ui.painter()
            .set(behind, egui::Shape::rect_filled(rect, 0.0, fill));
    }
    if hit
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        reveal(s, d, f);
    }
}
/// The first steps, on a sheet with nothing on it.
pub(super) fn welcome(ui: &Ui, s: &mut AppState, canvas: egui::Rect) {
    let c = &s.schematic;
    let blank = |x: &Sheet| {
        x.symbols.is_empty() && x.wires.is_empty() && x.children.is_empty() && x.shapes.is_empty()
    };
    let p = s.session.project();
    if c.tool != "select" || !p.sheets.get(&c.sheet).is_some_and(blank) {
        return;
    }
    let t = Tokens::get(ui.ctx());
    let mut act = None;
    egui::Area::new(egui::Id::unique("schematic.welcome"))
        .fixed_pos(canvas.center())
        .pivot(egui::Align2::CENTER_CENTER)
        .order(egui::Order::Middle)
        .constrain_to(canvas)
        .show(ui.ctx(), |ui| {
            ui.set_width(300.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    egui::RichText::new("This sheet is empty")
                        .heading()
                        .color(t.text),
                );
                let text = "Place a part, then press W and connect its pins.";
                ui.label(egui::RichText::new(text).color(t.text_dim));
                ui.add_space(Tokens::GAP);
                if forms::push_button(ui, "Open the library", false) {
                    act = Some(());
                }
            });
        });
    if act.is_some() {
        action(s, "tool.part");
    }
}
