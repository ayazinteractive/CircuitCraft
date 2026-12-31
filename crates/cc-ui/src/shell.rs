use cc_look::{Tokens, icons};
use egui::{
    Align2, Color32, FontId, Frame, Key, Margin, Modifiers, Order, Rect, Response, Role, Sense,
    Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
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
const APP_BAR: f32 = 34.0;
const RIBBON: f32 = 118.0;
pub const STRIP: f32 = 44.0;

/// Shared clickable surface: hover, selection, keyboard focus, accessible name and tooltip.
fn hit(ui: &mut Ui, size: Vec2, name: &str, tip: &str, enabled: bool, selected: bool) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| WidgetInfo::selected(Role::Button, enabled, selected, name));
    let tokens = Tokens::get(ui.ctx());
    if selected {
        ui.painter()
            .rect_filled(rect, Tokens::RADIUS, tokens.accent_soft);
    } else if enabled && response.hovered() {
        let fill = tokens.accent.gamma_multiply(0.18);
        ui.painter().rect_filled(rect, Tokens::RADIUS, fill);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            Tokens::RADIUS,
            Stroke::new(1.5, tokens.accent),
            StrokeKind::Inside,
        );
    }
    response.on_hover_text(tip)
}

fn icon_button(ui: &mut Ui, icon: &str, tip: &str, enabled: bool, color: Color32) -> bool {
    let response = hit(ui, Vec2::splat(Tokens::CONTROL), tip, tip, enabled, false);
    let color = if enabled {
        color
    } else {
        color.gamma_multiply(0.35)
    };
    let rect = Rect::from_center_size(response.rect.center(), Vec2::splat(18.0));
    icons::paint(ui, rect, icon, color);
    response.clicked()
}

fn text_width(ui: &Ui, text: &str, size: f32) -> f32 {
    ui.painter()
        .layout_no_wrap(
            text.to_owned(),
            FontId::proportional(size),
            Color32::PLACEHOLDER,
        )
        .size()
        .x
}

fn card(tokens: &Tokens) -> Frame {
    Frame::new()
        .fill(tokens.toolbar)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(Tokens::RADIUS_LG)
}

fn row(ui: &mut Ui, rect: Rect, layout: egui::Layout, add: impl FnOnce(&mut Ui)) {
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(layout), add);
}

/// The top app bar. Returns the id of the clicked button: "home" "save" "undo" "redo" "assistant" "theme" "settings".
pub fn app_bar(
    ui: &mut Ui,
    title: &str,
    dirty: bool,
    can_undo: bool,
    can_redo: bool,
) -> Option<String> {
    let tokens = Tokens::get(ui.ctx());
    // The bar is dark in the light theme too, so its text must always be light.
    let ink = Tokens::dark().text;
    let mut clicked = None;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), APP_BAR), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, tokens.app_bar);
    let inner = rect.shrink2(vec2(10.0, 0.0));

    let mut left_end = inner.left();
    let left = egui::Layout::left_to_right(egui::Align::Center);
    row(ui, inner, left, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.label(
            egui::RichText::new("CircuitCraft")
                .strong()
                .size(Tokens::BUTTON)
                .color(ink),
        );
        ui.add_space(Tokens::GAP);
        for (id, tip, enabled) in [
            ("home", "Home", true),
            ("save", "project.save", true),
            ("undo", "edit.undo", can_undo),
            ("redo", "edit.redo", can_redo),
        ] {
            if icon_button(ui, id, cc_look::text::t(tip), enabled, ink) {
                clicked = Some(id.to_owned());
            }
        }
        left_end = ui.min_rect().right();
    });
    let mut right_start = inner.right();
    let right = egui::Layout::right_to_left(egui::Align::Center);
    row(ui, inner, right, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (id, tip) in [
            ("settings", "Preferences"),
            ("theme", "Theme"),
            ("assistant", "assistant"),
        ] {
            if icon_button(ui, id, cc_look::text::t(tip), true, ink) {
                clicked = Some(id.to_owned());
            }
            right_start = ui.min_rect().left();
        }
    });

    let room = right_start - left_end - 2.0 * Tokens::GAP;
    if room > 60.0 {
        let width = (text_width(ui, title, Tokens::BODY) + 48.0).clamp(60.0, room.min(320.0));
        let half = width / 2.0;
        let x = rect.center().x.clamp(
            left_end + Tokens::GAP + half,
            (right_start - Tokens::GAP - half).max(left_end + Tokens::GAP + half),
        );
        let tab = Rect::from_center_size(pos2(x, rect.center().y), vec2(width, 26.0));
        ui.painter()
            .rect_filled(tab, Tokens::RADIUS, ink.gamma_multiply(0.12));
        let response = ui.interact(tab, ui.scope_id().with("document_tab"), Sense::hover());
        let name = if dirty {
            format!("{title} ({})", cc_look::text::t("unsaved"))
        } else {
            title.to_owned()
        };
        response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &name));
        response.on_hover_text(&name);
        ui.painter()
            .with_clip_rect(tab.shrink2(vec2(16.0, 0.0)))
            .text(
                tab.center(),
                Align2::CENTER_CENTER,
                title,
                FontId::proportional(Tokens::BODY),
                ink,
            );
        if dirty {
            let dot = pos2(tab.right() - 10.0, tab.center().y);
            ui.painter().circle_filled(dot, 3.5, tokens.warning);
        }
    }
    clicked
}

fn workspace_icon(name: &str) -> &'static str {
    let name = name.to_lowercase();
    if name.contains("pcb") || name.contains("board") {
        "pcb"
    } else if name.contains("sim") {
        "simulate"
    } else if name.contains("3d") {
        "view3d"
    } else if name.contains("library") {
        "library"
    } else {
        "schematic"
    }
}

fn workspace_card(ui: &mut Ui, workspaces: &[&str], workspace: &mut usize) {
    let tokens = Tokens::get(ui.ctx());
    let name = workspaces.get(*workspace).copied().unwrap_or_default();
    let (rect, response) = ui.allocate_exact_size(vec2(88.0, RIBBON), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let fill = if response.hovered() || response.has_focus() {
        tokens.panel_header
    } else {
        tokens.toolbar
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        Tokens::RADIUS_LG,
        fill,
        Stroke::new(1.0, tokens.border),
        StrokeKind::Inside,
    );
    let line = Rect::from_min_size(rect.min + vec2(8.0, 0.0), vec2(72.0, 3.0));
    painter.rect_filled(line, 1.5, tokens.accent);
    painter.text(
        pos2(rect.center().x, rect.bottom() - 32.0),
        Align2::CENTER_CENTER,
        name,
        FontId::proportional(Tokens::BUTTON),
        tokens.text,
    );
    let tip = pos2(rect.center().x, rect.bottom() - 12.0);
    painter.add(egui::Shape::convex_polygon(
        vec![
            tip + vec2(-4.0, -2.0),
            tip + vec2(4.0, -2.0),
            tip + vec2(0.0, 3.0),
        ],
        tokens.text_dim,
        Stroke::NONE,
    ));
    let icon = Rect::from_center_size(rect.center() - vec2(0.0, 18.0), Vec2::splat(42.0));
    icons::paint(ui, icon, workspace_icon(name), tokens.accent);
    let response = response.on_hover_text(cc_look::text::t("Workspace"));
    egui::Popup::menu(&response).show(|ui| {
        for (i, item) in workspaces.iter().enumerate() {
            if ui.selectable_label(i == *workspace, *item).clicked() {
                *workspace = i;
                ui.close();
            }
        }
    });
}

/// The workspace card on the left, tabs and sections on the right. Returns the id of the clicked button.
pub fn ribbon(
    ui: &mut Ui,
    workspaces: &[&str],
    workspace: &mut usize,
    tabs: &[Tab],
    tab: &mut usize,
) -> Option<String> {
    let tokens = Tokens::get(ui.ctx());
    let mut clicked = None;
    // A workspace change can reduce the number of tabs.
    *tab = (*tab).min(tabs.len().saturating_sub(1));
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), RIBBON), Sense::hover());
    let top = egui::Layout::left_to_right(egui::Align::Min);
    row(ui, rect, top, |ui| {
        workspace_card(ui, workspaces, workspace)
    });
    let mut right = rect;
    right.min.x = (rect.left() + 88.0 + Tokens::GAP).min(rect.right());
    ui.painter().add(card(&tokens).paint(right));
    let inner = right.shrink2(vec2(8.0, 5.0));
    let tab_row = Rect::from_min_size(inner.min, vec2(inner.width(), 26.0));
    row(ui, tab_row, top, |ui| {
        egui::ScrollArea::horizontal()
            .id_salt("ribbon_tabs")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (i, item) in tabs.iter().enumerate() {
                        let width = text_width(ui, &item.title, Tokens::BUTTON) + 24.0;
                        let selected = i == *tab;
                        let size = vec2(width, 24.0);
                        let response = hit(ui, size, &item.title, &item.title, true, selected);
                        ui.painter().text(
                            response.rect.center(),
                            Align2::CENTER_CENTER,
                            &item.title,
                            FontId::proportional(Tokens::BUTTON),
                            if selected {
                                tokens.text
                            } else {
                                tokens.text_dim
                            },
                        );
                        if response.clicked() {
                            *tab = i;
                        }
                    }
                });
            });
    });
    let tools = Rect::from_min_max(pos2(inner.left(), tab_row.bottom() + 4.0), inner.max);
    row(ui, tools, top, |ui| {
        egui::ScrollArea::horizontal()
            .id_salt(("ribbon_tools", *tab))
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 0.0);
                    let sections = tabs.get(*tab).map_or(&[][..], |t| &t.sections);
                    for (i, section) in sections.iter().enumerate() {
                        if i > 0 {
                            let (gap, _) = ui.allocate_exact_size(vec2(9.0, 74.0), Sense::hover());
                            ui.painter().vline(
                                gap.center().x,
                                gap.shrink(4.0).y_range(),
                                Stroke::new(1.0, tokens.border),
                            );
                        }
                        ui.vertical(|ui| {
                            let buttons = ui.horizontal(|ui| {
                                for button in &section.buttons {
                                    if tool_button(ui, button) {
                                        clicked = Some(button.id.clone());
                                    }
                                }
                            });
                            let width = text_width(ui, &section.title, 10.0);
                            let size = vec2(buttons.response.rect.width().max(width), 16.0);
                            let (label, _) = ui.allocate_exact_size(size, Sense::hover());
                            ui.painter().text(
                                label.center(),
                                Align2::CENTER_CENTER,
                                &section.title,
                                FontId::proportional(10.0),
                                tokens.text_dim,
                            );
                        });
                    }
                });
            });
    });
    clicked
}

fn tool_button(ui: &mut Ui, button: &Button) -> bool {
    let tokens = Tokens::get(ui.ctx());
    let width = (text_width(ui, &button.label, 11.0) + 12.0).max(46.0);
    let response = hit(
        ui,
        vec2(width, 56.0),
        &button.label,
        &button.label,
        button.enabled,
        button.active,
    );
    let fade = if button.enabled { 1.0 } else { 0.35 };
    let rect = response.rect;
    let icon = Rect::from_center_size(pos2(rect.center().x, rect.top() + 19.0), Vec2::splat(26.0));
    let color = if button.active {
        tokens.accent
    } else {
        tokens.text
    };
    icons::paint(ui, icon, &button.icon, color.gamma_multiply(fade));
    ui.painter().text(
        pos2(rect.center().x, rect.bottom() - 11.0),
        Align2::CENTER_CENTER,
        &button.label,
        FontId::proportional(11.0),
        tokens.text.gamma_multiply(fade),
    );
    response.clicked()
}

/// The bottom strip: a title and selectable cells (sheets, layers).
pub fn bottom_strip(
    ui: &mut Ui,
    title: &str,
    cells: &[(String, Option<egui::Color32>)],
    selected: &mut usize,
) {
    let tokens = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), STRIP), Sense::hover());
    ui.painter().add(card(&tokens).paint(rect));
    for x in 0..2_u8 {
        for y in 0..3_u8 {
            let at = pos2(
                rect.left() + 9.0 + 5.0 * f32::from(x),
                rect.center().y + 5.0 * (f32::from(y) - 1.0),
            );
            ui.painter().circle_filled(at, 1.2, tokens.text_dim);
        }
    }
    let mut inner = rect.shrink2(vec2(8.0, 7.0));
    inner.min.x = (rect.left() + 24.0).min(inner.max.x);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    row(ui, inner, layout, |ui| {
        ui.label(
            egui::RichText::new(title)
                .size(Tokens::BODY)
                .color(tokens.text_dim),
        );
        egui::ScrollArea::horizontal()
            .id_salt("strip_cells")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (i, (name, color)) in cells.iter().enumerate() {
                        let inset = if color.is_some() { 26.0 } else { 10.0 };
                        let width = text_width(ui, name, Tokens::BODY) + inset + 10.0;
                        let size = vec2(width, Tokens::CONTROL);
                        let response = hit(ui, size, name, name, true, i == *selected);
                        let start = response.rect.left_center();
                        if let Some(color) = color {
                            let square =
                                Rect::from_center_size(start + vec2(15.0, 0.0), Vec2::splat(11.0));
                            ui.painter().rect_filled(square, 2.0, *color);
                        }
                        ui.painter().text(
                            start + vec2(inset, 0.0),
                            Align2::LEFT_CENTER,
                            name,
                            FontId::proportional(Tokens::BODY),
                            tokens.text,
                        );
                        if response.clicked() {
                            *selected = i;
                        }
                    }
                });
            });
    });
}

/// A bar floating at the bottom center of the canvas; (id, icon, tooltip).
pub fn nav_bar(ui: &mut Ui, canvas: egui::Rect, items: &[(&str, &str, &str)]) -> Option<String> {
    let tokens = Tokens::get(ui.ctx());
    let mut clicked = None;
    egui::Area::new(ui.scope_id().with("nav_bar"))
        .order(Order::Middle)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(canvas.center_bottom() - vec2(0.0, 12.0))
        .constrain_to(canvas)
        .show(ui.ctx(), |ui| {
            card(&tokens).inner_margin(Margin::same(4)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (id, icon, tip) in items {
                        if icon_button(ui, icon, tip, true, tokens.text) {
                            clicked = Some((*id).to_owned());
                        }
                    }
                });
            });
        });
    clicked
}

/// Status pills at the top center of the canvas.
pub fn status_pills(
    ui: &mut Ui,
    canvas: egui::Rect,
    pills: &[(String, egui::Color32)],
) -> Option<usize> {
    if pills.is_empty() {
        return None;
    }
    let tokens = Tokens::get(ui.ctx());
    let mut clicked = None;
    egui::Area::new(ui.scope_id().with("status_pills"))
        .order(Order::Middle)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(canvas.center_top() + vec2(0.0, 12.0))
        .constrain_to(canvas)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                for (i, (text, color)) in pills.iter().enumerate() {
                    let size = vec2(text_width(ui, text, Tokens::BODY) + 36.0, 26.0);
                    let slot = ui.painter().add(egui::Shape::Noop);
                    let response = hit(ui, size, text, text, true, false);
                    let rect = response.rect;
                    ui.painter().set(
                        slot,
                        egui::epaint::RectShape::new(
                            rect,
                            13.0,
                            tokens.panel,
                            Stroke::new(1.0, *color),
                            StrokeKind::Inside,
                        ),
                    );
                    let start = rect.left_center();
                    ui.painter()
                        .circle_filled(start + vec2(14.0, 0.0), 4.0, *color);
                    ui.painter().text(
                        start + vec2(24.0, 0.0),
                        Align2::LEFT_CENTER,
                        text,
                        FontId::proportional(Tokens::BODY),
                        tokens.text,
                    );
                    if response.clicked() {
                        clicked = Some(i);
                    }
                }
            });
        });
    clicked
}

/// A titled window in the middle of the screen; the rest of the UI waits.
/// `false` when the user closed it with Esc, the close button or a click outside.
pub fn window(
    ctx: &egui::Context,
    icon: &str,
    title: &str,
    width: f32,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let tokens = Tokens::get(ctx);
    let screen = ctx.content_rect().size();
    let mut close = false;
    let modal = egui::Modal::new(egui::Id::unique(("cc_window", title)))
        .frame(crate::tree::card(&tokens))
        .show(ctx, |ui| {
            ui.set_width(width.min(screen.x - 40.0));
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            crate::tree::header(ui, &tokens, Some(icon), title);
            let bar = ui.min_rect();
            let at = Rect::from_center_size(
                pos2(bar.right() - 22.0, bar.center().y),
                Vec2::splat(Tokens::CONTROL),
            );
            row(
                ui,
                at,
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    close = icon_button(ui, "close", cc_look::text::t("Close"), true, tokens.text);
                },
            );
            egui::ScrollArea::vertical()
                .id_salt("cc_window_body")
                .max_height(screen.y - 80.0 - Tokens::HEADER)
                .show(ui, |ui| {
                    Frame::NONE.inner_margin(Margin::same(12)).show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::splat(Tokens::GAP);
                        body(ui);
                    });
                });
        });
    !(close || modal.should_close())
}

fn matches(query: &str, id: &str, name: &str) -> bool {
    let text = format!("{id} {name}").to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

/// The command search window, shown while open; (id, name, shortcut).
pub fn command_search(
    ctx: &egui::Context,
    open: &mut bool,
    query: &mut String,
    items: &[(String, String, String)],
) -> Option<String> {
    let state = egui::Id::unique("cc_command_search");
    if !*open {
        ctx.data_mut(|d| d.remove::<usize>(state));
        return None;
    }
    // Keys are consumed before the text box sees them; otherwise it drops focus on Esc and Enter.
    let (up, down, enter, escape) = ctx.input_mut(|i| {
        (
            i.consume_key(Modifiers::NONE, Key::ArrowUp),
            i.consume_key(Modifiers::NONE, Key::ArrowDown),
            i.consume_key(Modifiers::NONE, Key::Enter),
            i.consume_key(Modifiers::NONE, Key::Escape),
        )
    });
    if escape {
        *open = false;
        return None;
    }
    let area = state.with("area");
    let tokens = Tokens::get(ctx);
    let mut selected = ctx.data(|d| d.get_temp::<usize>(state)).unwrap_or(0);
    let mut chosen = None;
    let modal = egui::Modal::new(area)
        .area(egui::Modal::default_area(area).anchor(Align2::CENTER_TOP, vec2(0.0, 80.0)))
        .backdrop_color(Color32::TRANSPARENT)
        .frame(card(&tokens).inner_margin(Margin::same(8)))
        .show(ctx, |ui| {
            ui.set_width(460.0_f32.min(ctx.content_rect().width() - 40.0));
            let hint = cc_look::text::t("search_commands");
            let edit = ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text(hint)
                    .desired_width(f32::INFINITY),
            );
            edit.request_focus();
            if edit.changed() {
                selected = 0;
            }
            let found: Vec<_> = items
                .iter()
                .filter(|(id, name, _)| matches(query, id, name))
                .collect();
            if down {
                selected += 1;
            }
            if up {
                selected = selected.saturating_sub(1);
            }
            selected = selected.min(found.len().saturating_sub(1));
            if enter {
                chosen = found.get(selected).map(|item| item.0.clone());
            }
            if found.is_empty() {
                ui.label(
                    egui::RichText::new(cc_look::text::t("No matching commands"))
                        .color(tokens.text_dim),
                );
            }
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (i, (id, name, shortcut)) in found.into_iter().enumerate() {
                        let size = vec2(ui.available_width(), Tokens::CONTROL);
                        let response = hit(ui, size, name, id, true, i == selected);
                        let rect = response.rect.shrink2(vec2(8.0, 0.0));
                        for (at, align, text, color) in [
                            (rect.left_center(), Align2::LEFT_CENTER, name, tokens.text),
                            (
                                rect.right_center(),
                                Align2::RIGHT_CENTER,
                                shortcut,
                                tokens.text_dim,
                            ),
                        ] {
                            let font = FontId::proportional(Tokens::BODY);
                            ui.painter().text(at, align, text, font, color);
                        }
                        if i == selected && (up || down) {
                            response.scroll_to_me(None);
                        }
                        if response.clicked() {
                            chosen = Some(id.clone());
                        }
                    }
                });
        });
    if modal.should_close() {
        *open = false;
    }
    if chosen.is_some() {
        *open = false;
        query.clear();
    }
    ctx.data_mut(|d| d.insert_temp(state, selected));
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, mut add: impl FnMut(&mut Ui)) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 700.0))),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| add(ui)).textures_delta.clear();
    }

    fn click(at: egui::Pos2) -> Vec<egui::Event> {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        vec![egui::Event::PointerMoved(at), button(true), button(false)]
    }

    #[test]
    fn ribbon_click_respects_enabled_and_clamps_tab() {
        for enabled in [true, false] {
            let ctx = egui::Context::default();
            let tabs = [Tab {
                title: "Place".into(),
                sections: vec![Section {
                    title: "Parts".into(),
                    buttons: vec![Button {
                        id: "wire".into(),
                        label: "Wire".into(),
                        icon: "wire".into(),
                        enabled,
                        active: false,
                    }],
                }],
            }];
            let (mut workspace, mut tab, mut got) = (0, 9, None);
            let mut origin = egui::Pos2::ZERO;
            for pass in 0..3 {
                let events = if pass == 2 {
                    click(origin + vec2(88.0 + 8.0 + 8.0 + 20.0, 60.0))
                } else {
                    vec![]
                };
                frame(&ctx, events, |ui| {
                    origin = ui.cursor().min;
                    let id = ribbon(ui, &["Schematic"], &mut workspace, &tabs, &mut tab);
                    got = got.take().or(id);
                });
            }
            assert_eq!(tab, 0);
            assert_eq!(got.as_deref(), enabled.then_some("wire"));
        }
    }

    #[test]
    fn everything_draws_even_when_narrow() {
        let ctx = egui::Context::default();
        for width in [40.0, 300.0, 1000.0] {
            frame(&ctx, vec![], |ui| {
                ui.set_max_width(width);
                app_bar(ui, "divider", true, true, false);
                ribbon(ui, &[], &mut 0, &[], &mut 0);
                let cells = [("F.Cu".to_owned(), Some(Color32::RED)), ("B".into(), None)];
                bottom_strip(ui, "Layers", &cells, &mut 0);
                let canvas = Rect::from_min_size(pos2(0.0, 200.0), vec2(width, 300.0));
                nav_bar(ui, canvas, &[("fit", "fit", "Fit")]);
                status_pills(ui, canvas, &[("2 errors".into(), Color32::RED)]);
            });
        }
    }

    #[test]
    fn command_search_filters_and_uses_keys() {
        let ctx = egui::Context::default();
        let items = ["route.auto", "route.via", "erc.run"]
            .map(|id| (id.to_owned(), id.to_owned(), String::new()));
        let key = |key| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]
        };
        let (mut open, mut query, mut got) = (true, "ROUTE".to_owned(), None);
        for events in [vec![], key(Key::ArrowDown), key(Key::Enter)] {
            frame(&ctx, events, |ui| {
                let id = command_search(ui.ctx(), &mut open, &mut query, &items);
                got = got.take().or(id);
            });
        }
        assert_eq!(got.as_deref(), Some("route.via"));
        assert!(!open && query.is_empty());
        open = true;
        frame(&ctx, key(Key::Escape), |ui| {
            assert_eq!(
                command_search(ui.ctx(), &mut open, &mut query, &items),
                None
            );
        });
        assert!(!open);
    }

    #[test]
    fn click_outside_closes_search_and_window() {
        for (at, stays) in [(pos2(500.0, 110.0), true), (pos2(10.0, 600.0), false)] {
            let ctx = egui::Context::default();
            let (mut open, mut query) = (true, String::new());
            for events in [vec![], vec![], click(at)] {
                frame(&ctx, events, |ui| {
                    command_search(ui.ctx(), &mut open, &mut query, &[]);
                });
            }
            assert_eq!(open, stays);
        }
        for (at, stays) in [(pos2(500.0, 350.0), true), (pos2(10.0, 600.0), false)] {
            let ctx = egui::Context::default();
            let mut open = true;
            for events in [vec![], vec![], click(at)] {
                frame(&ctx, events, |ui| {
                    open = window(ui.ctx(), "settings", "Test", 400.0, |ui| {
                        ui.allocate_space(vec2(100.0, 200.0));
                    });
                });
            }
            assert_eq!(open, stays);
        }
    }

    #[test]
    fn every_workspace_has_its_own_icon() {
        let icons = ["Schematic", "PCB", "Simulate", "3D", "Library"].map(workspace_icon);
        assert_eq!(icons, ["schematic", "pcb", "simulate", "view3d", "library"]);
    }
}
