//! The menu of the canvas and the quick menus of the toolbar.
use super::{Derived, action, copy, go_to, movable, pick, symbols, with_wires};
use crate::state::AppState;
use cc_look::Tokens;
use cc_model::*;
use egui::{Key, KeyboardShortcut, Modifiers, Popup, PopupCloseBehavior, Ui};

const ALIGN: [(&str, &str); 8] = [
    ("left", "Align left"),
    ("center_x", "Align horizontal centers"),
    ("right", "Align right"),
    ("top", "Align top"),
    ("center_y", "Align vertical centers"),
    ("bottom", "Align bottom"),
    ("distribute_x", "Distribute horizontally"),
    ("distribute_y", "Distribute vertically"),
];
/// Power symbols of an installed library that most sheets need.
const POWER: [&str; 9] = [
    "+3V3", "+5V", "+12V", "-12V", "VDD", "VBUS", "GNDA", "GNDD", "PWR_FLAG",
];

/// Keys that belong to no command.
const CUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::X);
const ALL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::A);
const FIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F);

fn entry(ui: &mut Ui, text: &str, key: Option<KeyboardShortcut>, enabled: bool) -> bool {
    let key = key
        .map(|k| ui.ctx().format_shortcut(&k))
        .unwrap_or_default();
    ui.add_enabled(enabled, egui::Button::new(text).shortcut_text(key))
        .clicked()
}
fn align(ui: &mut Ui, s: &mut AppState) {
    let n = movable(&s.schematic.selected).len();
    for (i, (how, text)) in ALIGN.into_iter().enumerate() {
        if i == 3 || i == 6 {
            ui.separator();
        }
        let need = if how.starts_with("distribute") { 3 } else { 2 };
        if entry(ui, text, None, n >= need) {
            action(s, &format!("align:{how}"));
        }
    }
    ui.separator();
    if entry(ui, "Tidy up", None, n > 0) {
        action(s, "tidy");
    }
}
fn power(ui: &mut Ui, s: &mut AppState) {
    for name in ["GND", "VCC"] {
        if entry(ui, name, None, true) {
            pick(s, name, None);
        }
    }
    let Some(index) = cc_library::shared() else {
        return;
    };
    let ids = POWER.map(|n| (n, format!("power:{n}")));
    let known = |id: &str| index.entries.iter().any(|e| e.id == id);
    for (i, (name, id)) in ids.iter().filter(|x| known(&x.1)).enumerate() {
        if i == 0 {
            ui.separator();
        }
        if entry(ui, name, None, true) {
            pick(s, id, None);
        }
    }
}
/// The channels of the sheet on view.
fn channels(ui: &mut Ui, s: &mut AppState) {
    let uses = s.session.project().uses();
    let sheet = s.schematic.sheet;
    let now = super::channel(&uses, sheet, s.schematic.channel).map(|u| u.id);
    egui::ScrollArea::vertical()
        .max_height(360.0)
        .show(ui, |ui| {
            for u in uses.iter().filter(|u| u.drawing == sheet) {
                if ui.selectable_label(now == Some(u.id), &u.name).clicked() {
                    s.schematic.channel = Some(u.id);
                }
            }
        });
}
/// A toolbar button asked for a menu: it opens where the pointer is.
pub(super) fn quick(ui: &Ui, s: &mut AppState) {
    let menu = s.schematic.menu.clone();
    if menu.is_empty() {
        return;
    }
    let id = egui::Id::unique("schematic.quick").with(&menu);
    let at = ui.data(|d| d.get_temp::<egui::Pos2>(id));
    let Some(at) = at else {
        let at = ui.input(|i| i.pointer.interact_pos());
        let at = at.unwrap_or(ui.max_rect().center());
        ui.data_mut(|d| d.insert_temp(id, at));
        // The click that asked for the menu must not close it again.
        ui.ctx().request_repaint();
        return;
    };
    let mut open = true;
    Popup::new(id, ui.ctx().clone(), at, ui.layer_id())
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .style(egui::containers::menu::menu_style)
        .close_behavior(PopupCloseBehavior::CloseOnClick)
        .open_bool(&mut open)
        .show(|ui| {
            Tokens::menu(ui);
            ui.set_min_width(200.0);
            match menu.as_str() {
                "menu.power" => power(ui, s),
                "menu.channel" => channels(ui, s),
                _ => align(ui, s),
            }
        });
    if !open {
        s.schematic.menu.clear();
        ui.data_mut(|d| d.remove_temp::<egui::Pos2>(id));
    }
}
/// The menu for what was right-clicked; the canvas selects that first.
pub(super) fn context(ui: &Ui, s: &mut AppState, d: &Derived) {
    let canvas = s.schematic.widget.and_then(|id| ui.ctx().read_response(id));
    let Some(canvas) = canvas else { return };
    if s.schematic.tool != "select" && canvas.secondary_clicked() {
        // The right button ends a tool, as Esc does.
        super::set_tool(s, "select");
        return;
    }
    if s.schematic.tool != "select" {
        return;
    }
    canvas.context_menu(|ui| {
        Tokens::menu(ui);
        ui.set_min_width(200.0);
        body(ui, s, d);
    });
}
fn body(ui: &mut Ui, s: &mut AppState, d: &Derived) {
    let items = movable(&s.schematic.selected);
    let parts = symbols(&items);
    let key = |s: &AppState, id: &str| s.prefs.key(id);
    if !parts.is_empty() {
        for (id, text) in [("rotate", "Rotate"), ("mirror", "Mirror")] {
            if entry(ui, text, key(s, &format!("schematic.{id}")), true) {
                action(s, id);
            }
        }
        let sheet = d.project.sheets.get(&s.schematic.sheet);
        let of = |id: &SymbolId| sheet.and_then(|x| x.symbols.get(id));
        let fitted = parts.iter().filter_map(of).any(super::props::fitted);
        let text = if fitted { "Do not fit" } else { "Fit" };
        let power =
            |id: &SymbolId| of(id).is_none_or(|y| !super::project::is_component(&d.project, y));
        if !parts.iter().all(power) && entry(ui, text, None, true) {
            super::props::set_fitted(s, &parts, !fitted);
        }
    }
    if super::on_board(s).is_some() && entry(ui, "Show on board", None, true) {
        action(s, "show.board");
    }
    if let [Item::Sheet(_, child)] = items[..]
        && entry(ui, "Open sheet", None, true)
    {
        go_to(s, child);
    }
    if let [Item::Wire(sheet, id)] = items[..] {
        let net = d.nets.iter().find(|n| n.wires.contains(&(sheet, id)));
        if let Some(net) = net
            && entry(
                ui,
                &format!("Select net {}", cc_canvas::net_label(&net.name)),
                None,
                true,
            )
        {
            s.schematic.selected = with_wires(d, vec![Item::Net(net.name.clone())]);
        }
    }
    if let [Item::Wire(..)] = items[..]
        && entry(ui, "Straighten", None, true)
    {
        action(s, "tidy");
    }
    if let [Item::Sheet(_, child)] = items[..] {
        let own = |u: &&Use| u.id == child && u.number == 0 && !u.suffix.is_empty();
        if let Some(u) = d.uses.iter().find(own)
            && entry(ui, "Give it a drawing of its own", None, true)
        {
            super::props::separate(s, &u.name);
        }
    }
    if items.len() > 1 {
        ui.menu_button("Align and distribute", |ui| {
            Tokens::menu(ui);
            align(ui, s);
        });
    }
    let some = !items.is_empty();
    if some {
        ui.separator();
        if entry(ui, "Cut", Some(CUT), true) && copy(ui.ctx(), s) {
            action(s, "delete");
        }
        if entry(ui, "Copy", key(s, "edit.copy"), true) {
            copy(ui.ctx(), s);
        }
    }
    if entry(ui, "Paste", key(s, "edit.paste"), true) {
        // Only the window system can read the clipboard; it answers with a paste event.
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
    }
    if some {
        if entry(ui, "Duplicate", key(s, "edit.duplicate"), true) {
            action(s, "duplicate");
        }
        ui.separator();
        if entry(ui, "Delete", key(s, "edit.delete"), true) {
            action(s, "delete");
        }
        return;
    }
    if entry(ui, "Select all", Some(ALL), true) {
        action(s, "select_all");
    }
    ui.separator();
    for (id, tool, text) in [
        ("schematic.place", "tool.part", "Place part…"),
        ("schematic.wire", "tool.wire", "Draw wire"),
    ] {
        if entry(ui, text, key(s, id), true) {
            action(s, tool);
        }
    }
    ui.separator();
    if entry(ui, "Fit the sheet", Some(FIT), true) {
        s.schematic.fitted = false;
    }
}
