//! The bars around the canvas: top bar, toolbar, status bar. Windows and notices are in `overlay`.
pub use crate::base::keycap;
use crate::base::{hit, icon_at, icon_button, line, segments, text_width, tip};
pub use crate::overlay::{
    Command, Hit, Kind, Page, busy, command_palette, confirm, drag_label, drop_mark, pages,
    progress, step, toast, window,
};
use cc_look::{Tokens, fonts};
use egui::{
    Align, Align2, Color32, Frame, Layout, Margin, Order, Rect, Role, Sense, Stroke, StrokeKind,
    Ui, Vec2, WidgetInfo, pos2, vec2,
};
#[derive(Clone, Debug)]
pub struct Button {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub enabled: bool,
    pub active: bool,
}
#[derive(Clone, Debug)]
pub struct Section {
    pub title: String,
    pub buttons: Vec<Button>,
}
#[derive(Clone, Debug)]
pub struct Tab {
    pub title: String,
    pub sections: Vec<Section>,
}
pub const TOP_BAR: f32 = 46.0;
pub const TOOLBAR: f32 = 44.0;
pub const STATUS_BAR: f32 = 34.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Good,
    Warning,
    Error,
    Busy,
}
/// The icon and color of a tone; the icon says the same as the color.
pub(crate) fn tone(ui: &Ui, tone: Tone) -> (&'static str, Color32) {
    let tk = Tokens::get(ui.ctx());
    match tone {
        Tone::Plain | Tone::Busy => ("info", tk.text_dim),
        Tone::Good => ("check", tk.success),
        Tone::Warning => ("warning", tk.warning),
        Tone::Error => ("error", tk.error),
    }
}
/// Height of what lies in the status bar.
const CHIP: f32 = 24.0;
/// One entry on the right of the status bar. With an id it can be clicked.
#[derive(Clone, Debug)]
pub struct Status {
    pub id: String,
    pub text: String,
    pub tone: Tone,
}
fn row(ui: &mut Ui, rect: Rect, layout: Layout, add: impl FnOnce(&mut Ui)) {
    // Not a scope: the rows of a bar lie side by side and must not move the cursor of the bar.
    add(&mut ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout)));
}
/// Bottom bar of a workspace: tabs (sheets, layers) on the left, status on the right. Returns the clicked id.
pub fn status_bar(
    ui: &mut Ui,
    tabs: &[(String, Option<Color32>)],
    selected: &mut usize,
    items: &[Status],
) -> Option<String> {
    let tk = Tokens::get(ui.ctx());
    let mut clicked = None;
    egui::Panel::bottom("cc_status")
        .exact_size(STATUS_BAR)
        .show_separator_line(false)
        .frame(Frame::NONE.fill(tk.app_bar))
        .show(ui, |ui| {
            let full = ui.max_rect();
            let mut rest = full.shrink2(vec2(4.0, 0.0));
            row(ui, rest, Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for s in items.iter().rev().filter(|s| !s.text.is_empty()) {
                    if status(ui, s) {
                        clicked = Some(s.id.clone());
                    }
                }
                rest.max.x = ui.min_rect().left() - Tokens::GAP;
            });
            if rest.width() < 40.0 {
                return;
            }
            row(ui, rest, Layout::left_to_right(Align::Center), |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("status_tabs")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for (i, (name, color)) in tabs.iter().enumerate() {
                                if status_tab(ui, name, *color, i == *selected) {
                                    *selected = i;
                                }
                            }
                        });
                    });
            });
        });
    clicked
}
fn status(ui: &mut Ui, s: &Status) -> bool {
    let tk = Tokens::get(ui.ctx());
    let number =
        s.id.is_empty() && s.text.contains(", ") && s.text.contains(|c: char| c.is_ascii_digit());
    let font = if number {
        egui::FontId::monospace(Tokens::SMALL)
    } else {
        egui::FontId::proportional(Tokens::SMALL)
    };
    let mark = if s.tone == Tone::Plain { 0.0 } else { 18.0 };
    let mut width = text_width(ui, &s.text, font.clone()) + mark + 16.0;
    if number {
        // Positions change with every move of the pointer; their neighbours must stay where they are.
        width = (width / 24.0).ceil() * 24.0;
    }
    let size = vec2(width + 4.0, CHIP);
    // Every entry has its own plate, so that neighbours do not run into each other.
    let back = ui.painter().add(egui::Shape::Noop);
    let (rect, clicked) = if s.id.is_empty() {
        let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
        r.widget_info(|| WidgetInfo::labeled(Role::Label, true, &s.text));
        (rect, false)
    } else {
        let r = hit(ui, size, &s.text, true, false);
        (r.rect, r.clicked())
    };
    let y = rect.center().y;
    let x = rect.left() + 10.0;
    let fill = match s.tone {
        Tone::Warning | Tone::Error => tk.panel.lerp_to_gamma(tone(ui, s.tone).1, 0.12),
        _ => tk.panel,
    };
    let shape = egui::Shape::rect_filled(rect, Tokens::RADIUS, fill);
    ui.painter().set(back, shape);
    if s.tone == Tone::Busy {
        let at = Rect::from_center_size(pos2(x + 6.0, y), Vec2::splat(12.0));
        egui::Spinner::new().color(tk.text_dim).paint_at(ui, at);
    } else if mark > 0.0 {
        let (icon, ink) = tone(ui, s.tone);
        let at = Rect::from_center_size(pos2(x + 6.0, y), Vec2::splat(13.0));
        cc_look::icons::paint(ui, at, icon, ink);
    }
    let ink = if s.id.is_empty() {
        tk.text_dim
    } else {
        tk.text
    };
    ui.painter()
        .text(pos2(x + mark, y), Align2::LEFT_CENTER, &s.text, font, ink);
    clicked
}
fn status_tab(ui: &mut Ui, name: &str, color: Option<Color32>, selected: bool) -> bool {
    let tk = Tokens::get(ui.ctx());
    let font = fonts::medium(ui.ctx(), Tokens::SMALL);
    let mark = if color.is_some() { 16.0 } else { 0.0 };
    let width = text_width(ui, name, font.clone()) + mark + 20.0;
    let (rect, r) = ui.allocate_exact_size(vec2(width + 4.0, CHIP), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, name));
    let p = ui.painter();
    if selected {
        let edge = Stroke::new(1.0, tk.border);
        p.rect(rect, Tokens::RADIUS, tk.pill, edge, StrokeKind::Inside);
    } else if r.hovered() {
        p.rect_filled(rect, Tokens::RADIUS, tk.hover);
    }
    crate::base::focus_ring(ui, rect, &r);
    let y = rect.center().y;
    if let Some(color) = color {
        let at = Rect::from_center_size(pos2(rect.left() + 17.0, y), Vec2::splat(9.0));
        let edge = Stroke::new(1.0, tk.field_border);
        p.rect(at, 3.0, color, edge, StrokeKind::Outside);
    }
    let ink = if selected { tk.text } else { tk.text_dim };
    let at = pos2(rect.left() + 12.0 + mark, y);
    p.text(at, Align2::LEFT_CENTER, name, font, ink);
    r.clicked()
}

/// What the top bar shows.
#[derive(Clone, Debug, Default)]
pub struct TopBar<'a> {
    /// The project; empty on the start page, which has none.
    pub title: &'a str,
    pub dirty: bool,
    pub workspaces: &'a [&'a str],
    pub can_undo: bool,
    pub can_redo: bool,
    pub assistant: bool,
    /// The rows of the menu at the right: ids and labels.
    pub menu: &'a [(&'static str, &'a str)],
    /// Left and right dock: shown or not. `None` hides the buttons.
    pub docks: Option<[bool; 2]>,
}
/// The first row: home, project, workspaces, search. Returns the id of the clicked button; `key` gives the
/// shortcut of an id.
pub fn top_bar(
    ui: &mut Ui,
    bar: &TopBar,
    workspace: &mut usize,
    key: &dyn Fn(&str) -> String,
) -> Option<&'static str> {
    let tk = Tokens::get(ui.ctx());
    let mut clicked = None;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), TOP_BAR), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, tk.app_bar);
    let inner = rect.shrink2(vec2(8.0, 0.0));
    let font = fonts::medium(ui.ctx(), Tokens::BODY);
    let middle: f32 = bar
        .workspaces
        .iter()
        .map(|w| text_width(ui, w, font.clone()) + 22.0)
        .sum::<f32>()
        + 6.0;
    // The workspaces are the middle; when there is no room for both sides they win.
    let half = middle / 2.0 + 8.0;
    let left = Rect::from_min_max(inner.min, pos2(rect.center().x - half, inner.max.y));
    let right = Rect::from_min_max(pos2(rect.center().x + half, inner.min.y), inner.max);
    row(ui, left, Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let mut button = |ui: &mut Ui, id, icon, text, on| {
            if ui.available_width() >= Tokens::CONTROL
                && icon_button(ui, icon, text, &key(id), on, false).clicked()
            {
                clicked = Some(id);
            }
        };
        button(ui, "app.home", "home", "Start page", true);
        if bar.title.is_empty() {
            return;
        }
        let used = 3.0 * (Tokens::CONTROL + 2.0) + 24.0;
        let room = (ui.available_width() - used).max(0.0);
        let width = text_width(ui, bar.title, font.clone()).min(room);
        let size = vec2(width + 16.0, Tokens::CONTROL);
        let (at, r) = ui.allocate_exact_size(size, Sense::hover());
        let name = if bar.dirty {
            format!("{} ({})", bar.title, cc_look::text::t("unsaved"))
        } else {
            bar.title.to_owned()
        };
        r.widget_info(|| WidgetInfo::labeled(Role::Label, true, &name));
        r.on_hover_text(&name);
        let start = at.left_center() + vec2(6.0, 0.0);
        let used = line(
            ui,
            start,
            Align2::LEFT_CENTER,
            bar.title,
            font,
            tk.text,
            width,
        );
        if bar.dirty {
            let dot = start + vec2(used + 8.0, 0.0);
            ui.painter().circle_filled(dot, 3.0, tk.warning);
        }
        ui.add_space(6.0);
        button(ui, "project.save", "save", "Save", true);
        button(ui, "edit.undo", "undo", "Undo", bar.can_undo);
        button(ui, "edit.redo", "redo", "Redo", bar.can_redo);
    });
    row(ui, right, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let docks = bar.docks.unwrap_or_default();
        let r = icon_button(ui, "more", "More", "", true, false);
        egui::Popup::menu(&r).show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (id, text) in bar.menu {
                if crate::forms::menu_row(ui, text, &key(id), false).clicked() {
                    clicked = Some(id);
                    ui.close();
                }
            }
        });
        for (id, icon, text, on, show) in [
            ("app.preferences", "settings", "Preferences", false, true),
            (
                "app.assistant",
                "assistant",
                "Assistant",
                bar.assistant,
                true,
            ),
            (
                "app.right_dock",
                "panel_right",
                "Right panel",
                docks[1],
                bar.docks.is_some(),
            ),
            (
                "app.left_dock",
                "panel_left",
                "Left panel",
                docks[0],
                bar.docks.is_some(),
            ),
        ] {
            let mut toggled = false;
            if show && ui.available_width() >= Tokens::CONTROL {
                // An open panel is the usual state, so it is not marked with the accent color.
                let quiet = id.ends_with("_dock");
                let r = icon_button(ui, icon, text, &key(id), true, on && !quiet);
                toggled = r.clicked();
            }
            if toggled {
                clicked = Some(id);
            }
        }
        ui.add_space(6.0);
        let width = ui.available_width().min(200.0);
        if width >= 90.0 {
            if search_button(ui, width, &key("app.search")) {
                clicked = Some("app.search");
            }
        } else if ui.available_width() >= Tokens::CONTROL {
            let r = icon_button(ui, "search", "Search", &key("app.search"), true, false);
            if r.clicked() {
                clicked = Some("app.search");
            }
        }
    });
    if !bar.workspaces.is_empty() && middle <= rect.width() {
        let at = Rect::from_center_size(rect.center(), vec2(middle, Tokens::CONTROL));
        row(ui, at, Layout::left_to_right(Align::Center), |ui| {
            let names = bar.workspaces;
            segments(ui, "workspaces", Role::Tab, names, workspace, None);
        });
    }
    clicked
}
fn search_button(ui: &mut Ui, width: f32, key: &str) -> bool {
    let tk = Tokens::get(ui.ctx());
    let (rect, r) = ui.allocate_exact_size(vec2(width, Tokens::CONTROL), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, cc_look::text::t("search")));
    let fill = if r.hovered() { tk.hover } else { tk.panel };
    let edge = Stroke::new(1.0, tk.border);
    ui.painter()
        .rect(rect, Tokens::RADIUS, fill, edge, StrokeKind::Inside);
    crate::base::focus_ring(ui, rect, &r);
    let y = rect.center().y;
    icon_at(ui, pos2(rect.left() + 16.0, y), "search", tk.text_dim);
    let end = pos2(rect.right() - 9.0, y);
    let small = egui::FontId::proportional(Tokens::SMALL);
    let used = line(
        ui,
        end,
        Align2::RIGHT_CENTER,
        &keycap(key),
        small,
        tk.text_dim,
        60.0,
    );
    let at = pos2(rect.left() + 30.0, y);
    let text = cc_look::text::t("search");
    let room = width - used - 44.0;
    line(
        ui,
        at,
        Align2::LEFT_CENTER,
        text,
        fonts::body(),
        tk.text_dim,
        room,
    );
    r.clicked()
}

fn place_id(id: &str) -> egui::Id {
    egui::Id::unique(("cc_button_at", id))
}
fn keep_place(ui: &Ui, id: &str, rect: egui::Rect) {
    let pass = ui.ctx().cumulative_pass_nr();
    ui.data_mut(|d| d.insert_temp(place_id(id), (pass, rect)));
}
/// Where the toolbar shows the button with this id, if it does.
pub fn button_at(ctx: &egui::Context, id: &str) -> Option<egui::Rect> {
    let (pass, rect) = ctx.data(|d| d.get_temp::<(u64, egui::Rect)>(place_id(id)))?;
    (pass + 2 >= ctx.cumulative_pass_nr()).then_some(rect)
}
/// The row of tools: tab names, icons in groups, and the labelled main action at the right. Tools that do
/// not fit go to a menu. `main` is the id of one of the buttons; `key` gives the shortcut of an id.
pub fn toolbar(
    ui: &mut Ui,
    tabs: &[Tab],
    tab: &mut usize,
    main: Option<&str>,
    key: &dyn Fn(&str) -> String,
) -> Option<String> {
    let tk = Tokens::get(ui.ctx());
    let mut clicked = None;
    // A workspace change can reduce the number of tabs.
    *tab = (*tab).min(tabs.len().saturating_sub(1));
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), TOOLBAR), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, tk.toolbar);
    let mut inner = rect.shrink2(vec2(8.0, 0.0));
    let buttons = || {
        tabs.iter()
            .flat_map(|t| &t.sections)
            .flat_map(|s| &s.buttons)
    };
    let main = main.and_then(|id| buttons().find(|b| b.id == id));
    if let Some(b) = main.filter(|_| inner.width() > 300.0) {
        let primary = !crate::forms::has_primary(ui);
        row(ui, inner, Layout::right_to_left(Align::Center), |ui| {
            let r = ui.add_enabled_ui(b.enabled, |ui| {
                crate::forms::button(ui, &tk, &b.label, primary)
            });
            keep_place(ui, &b.id, r.inner.rect);
            if tip(r.inner, &b.label, &key(&b.id)).clicked() {
                clicked = Some(b.id.clone());
            }
            inner.max.x = ui.min_rect().left() - Tokens::GAP;
        });
    }
    row(ui, inner, Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        tab_names(ui, tabs, tab, inner.width() * 0.5);
        let sections = tabs.get(*tab).map_or(&[][..], |t| &t.sections);
        // The main action is not shown twice.
        let own = |b: &&Button| main.is_none_or(|m| m.id != b.id);
        let groups: Vec<Vec<&Button>> = sections
            .iter()
            .map(|s| s.buttons.iter().filter(own).collect())
            .filter(|g: &Vec<_>| !g.is_empty())
            .collect();
        // Each group lies on a plate of its own.
        let (step, gap) = (Tokens::CONTROL, 14.0);
        let plate = |ui: &Ui, place: egui::layers::ShapeIdx, rect: Option<Rect>| {
            if let Some(rect) = rect {
                let edge = Stroke::new(1.0, tk.border);
                let back = egui::epaint::RectShape::new(
                    rect.expand(2.0),
                    Tokens::RADIUS + 2,
                    tk.panel,
                    edge,
                    StrokeKind::Inside,
                );
                ui.painter().set(place, back);
            }
        };
        let total: f32 = groups.iter().map(|g| g.len() as f32 * step + gap).sum();
        let mut room = ui.available_width();
        if total > room {
            room -= step;
        }
        let mut hidden: Vec<&Button> = Vec::new();
        ui.spacing_mut().item_spacing.x = 0.0;
        if tabs.len() < 2 {
            // The first plate stands on the edge of the dock below.
            ui.add_space(2.0 - gap / 2.0);
        }
        for group in &groups {
            if hidden.is_empty() && room >= gap + step {
                ui.add_space(gap / 2.0);
                room -= gap;
            }
            let (place, mut all) = (ui.painter().add(egui::Shape::Noop), None::<Rect>);
            for b in group {
                if room < step || !hidden.is_empty() {
                    hidden.push(b);
                    continue;
                }
                room -= step;
                let r = icon_button(ui, &b.icon, &b.label, &key(&b.id), b.enabled, b.active);
                keep_place(ui, &b.id, r.rect);
                all = Some(all.map_or(r.rect, |a| a.union(r.rect)));
                if r.clicked() {
                    clicked = Some(b.id.clone());
                }
            }
            plate(ui, place, all);
            if all.is_some() {
                ui.add_space(gap / 2.0);
            }
        }
        if hidden.is_empty() || ui.available_width() < Tokens::CONTROL {
            return;
        }
        let r = icon_button(ui, "more", "More tools", "", true, false);
        egui::Popup::menu(&r).show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for b in hidden {
                ui.add_enabled_ui(b.enabled, |ui| {
                    if crate::forms::menu_row(ui, &b.label, &key(&b.id), b.active).clicked() {
                        clicked = Some(b.id.clone());
                        ui.close();
                    }
                });
            }
        });
    });
    clicked
}
/// The names of the tabs, or one button with a menu when they need more than `room`.
fn tab_names(ui: &mut Ui, tabs: &[Tab], tab: &mut usize, room: f32) {
    if tabs.len() < 2 {
        return;
    }
    let font = fonts::medium(ui.ctx(), Tokens::BODY);
    let width = |t: &Tab| text_width(ui, &t.title, font.clone()) + 22.0;
    if tabs.iter().map(width).sum::<f32>() + 6.0 <= room {
        let names: Vec<&str> = tabs.iter().map(|t| t.title.as_str()).collect();
        segments(ui, "toolbar_tabs", Role::Tab, &names, tab, None);
        return;
    }
    let Some(now) = tabs.get(*tab).filter(|t| width(t) <= room) else {
        return;
    };
    let r = crate::forms::button(ui, &Tokens::get(ui.ctx()), &now.title, false);
    egui::Popup::menu(&r).show(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, t) in tabs.iter().enumerate() {
            if crate::forms::menu_row(ui, &t.title, "", i == *tab).clicked() {
                *tab = i;
                ui.close();
            }
        }
    });
}
/// A bar floating at the bottom right of the canvas; (id, icon, tooltip).
pub fn nav_bar(ui: &mut Ui, canvas: egui::Rect, items: &[(&str, &str, &str)]) -> Option<String> {
    let tk = Tokens::get(ui.ctx());
    let mut clicked = None;
    egui::Area::new(ui.scope_id().with("nav_bar"))
        .order(Order::Middle)
        .pivot(Align2::RIGHT_BOTTOM)
        .fixed_pos(canvas.right_bottom() - vec2(12.0, 12.0))
        .constrain_to(canvas)
        .show(ui.ctx(), |ui| {
            Frame::NONE
                .fill(tk.panel)
                .stroke(Stroke::new(1.0, tk.border))
                .corner_radius(Tokens::RADIUS + 2)
                .inner_margin(Margin::same(3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (id, icon, text) in items {
                            if icon_button(ui, icon, text, "", true, false).clicked() {
                                clicked = Some((*id).to_owned());
                            }
                        }
                    });
                });
        });
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::tests::{click, frame};

    fn tabs(count: usize, enabled: bool) -> Vec<Tab> {
        let buttons = (0..count).map(|i| Button {
            id: format!("t{i}"),
            label: format!("Tool {i}"),
            icon: "wire".into(),
            enabled,
            active: false,
        });
        vec![Tab {
            title: "Place".into(),
            sections: vec![Section {
                title: "Parts".into(),
                buttons: buttons.collect(),
            }],
        }]
    }
    /// Clicks at `x` in the toolbar and returns the clicked id and whether the overflow menu opened.
    fn press(count: usize, enabled: bool, main: Option<&str>, x: f32) -> (Option<String>, bool) {
        let (ctx, tabs) = (egui::Context::default(), tabs(count, enabled));
        let (mut tab, mut got) = (9, None);
        for events in [vec![], vec![], click(pos2(x, 20.0)), vec![]] {
            frame(&ctx, events, |ui| {
                let id = toolbar(ui, &tabs, &mut tab, main, &|_| String::new());
                got = got.take().or(id);
            });
        }
        assert_eq!(tab, 0);
        (got, egui::Popup::is_any_open(&ctx))
    }
    #[test]
    fn tools_respect_enabled_and_overflow_goes_to_a_menu() {
        let first = 8.0 + 14.0;
        assert_eq!(press(3, true, None, first).0.as_deref(), Some("t0"));
        assert_eq!(press(3, false, None, first).0, None);
        // The main action is at the right with its name, and not among the icons.
        let (id, _) = press(3, true, Some("t0"), first);
        assert_eq!(id.as_deref(), Some("t1"));
        let (id, _) = press(3, true, Some("t0"), 970.0);
        assert_eq!(id.as_deref(), Some("t0"));
        // 1000 pt hold 32 tools and the menu button.
        assert!(!press(20, true, None, 952.0).1);
        assert!(press(60, true, None, 952.0).1);
    }
    #[test]
    fn the_toolbar_steps_back_for_the_main_action_of_a_form() {
        let ctx = egui::Context::default();
        for form in [false, true, false] {
            let mut quiet = false;
            for _ in 0..2 {
                frame(&ctx, vec![], |ui| {
                    quiet = crate::forms::has_primary(ui);
                    if form {
                        crate::forms::push_button(ui, "Annotate", true);
                    }
                });
            }
            assert_eq!(quiet, form);
        }
    }
    #[test]
    fn workspace_switch_and_search_work() {
        let ctx = egui::Context::default();
        let bar = TopBar {
            title: "divider",
            workspaces: &["Schematic", "PCB"],
            docks: Some([true, true]),
            ..Default::default()
        };
        let (mut workspace, mut got) = (0, None);
        for x in [530.0, 780.0] {
            for events in [vec![], click(pos2(x, 20.0)), vec![]] {
                frame(&ctx, events, |ui| {
                    got = top_bar(ui, &bar, &mut workspace, &|_| "Cmd+K".into()).or(got);
                });
            }
        }
        assert_eq!((workspace, got), (1, Some("app.search")));
    }
    #[test]
    fn everything_draws_even_when_narrow() {
        let ctx = egui::Context::default();
        for width in [40.0, 300.0, 1000.0] {
            frame(&ctx, vec![], |ui| {
                ui.set_max_width(width);
                let bar = TopBar {
                    title: "divider",
                    dirty: true,
                    workspaces: &["Schematic", "PCB", "Simulate"],
                    ..Default::default()
                };
                top_bar(ui, &bar, &mut 0, &|_| String::new());
                toolbar(ui, &[], &mut 0, None, &|_| String::new());
                toolbar(ui, &tabs(9, true), &mut 0, Some("t3"), &|_| "W".into());
                let cells = [("F.Cu".to_owned(), Some(Color32::RED)), ("B".into(), None)];
                let canvas = Rect::from_min_size(pos2(0.0, 200.0), vec2(width, 300.0));
                nav_bar(ui, canvas, &[("fit", "fit", "Fit")]);
                let status = [Status {
                    id: "erc".into(),
                    text: "2 errors".into(),
                    tone: Tone::Error,
                }];
                status_bar(ui, &cells, &mut 0, &status);
            });
        }
    }
    #[test]
    fn status_bar_selects_tabs_and_reports_clicks() {
        let ctx = egui::Context::default();
        let tabs = [("Main".to_owned(), None), ("Power".to_owned(), None)];
        let items = [Status {
            id: "erc".into(),
            text: "2 errors".into(),
            tone: Tone::Error,
        }];
        let (mut now, mut got) = (0, None);
        for x in [70.0, 960.0] {
            for events in [vec![], vec![], click(pos2(x, 686.0)), vec![]] {
                frame(&ctx, events, |ui| {
                    got = status_bar(ui, &tabs, &mut now, &items).or(got.take());
                });
            }
        }
        assert_eq!((now, got.as_deref()), (1, Some("erc")));
    }
}
