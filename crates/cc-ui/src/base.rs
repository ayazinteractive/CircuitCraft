//! What every component shares: the clickable surface, tooltips, icon buttons and keys as symbols.
use cc_look::{Tokens, fonts, icons};
use egui::{
    Color32, FontId, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, vec2,
};

/// A clickable surface with hover, press, selection, keyboard focus and an accessible name.
pub(crate) fn hit(ui: &mut Ui, size: Vec2, name: &str, enabled: bool, selected: bool) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, r) = ui.allocate_exact_size(size, sense);
    r.widget_info(|| WidgetInfo::selected(Role::Button, enabled, selected, name));
    surface(ui, rect, &r, enabled, selected);
    r
}
pub(crate) fn surface(ui: &Ui, rect: Rect, r: &Response, enabled: bool, selected: bool) {
    let tk = Tokens::get(ui.ctx());
    let fill = if !enabled {
        Color32::TRANSPARENT
    } else if selected {
        tk.accent_soft
    } else if r.is_pointer_button_down_on() {
        tk.pressed
    } else if r.hovered() {
        tk.hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, Tokens::RADIUS, fill);
    focus_ring(ui, rect, r);
}
pub(crate) fn focus_ring(ui: &Ui, rect: Rect, r: &Response) {
    if r.has_focus() {
        let stroke = Stroke::new(1.5, Tokens::get(ui.ctx()).accent);
        ui.painter()
            .rect_stroke(rect, Tokens::RADIUS, stroke, StrokeKind::Inside);
    }
}
/// A tooltip with the action's name and its shortcut.
pub(crate) fn tip(r: Response, text: &str, key: &str) -> Response {
    if text.is_empty() {
        return r;
    }
    r.on_hover_ui(|ui| {
        let tk = Tokens::get(ui.ctx());
        ui.horizontal(|ui| {
            ui.label(text);
            if !key.is_empty() {
                ui.label(egui::RichText::new(keycap(key)).color(tk.text_dim));
            }
        });
    })
}
/// "Cmd+Shift+Z" as the menus of this system write it: "⇧⌘Z" on macOS, "Ctrl+Shift+Z" elsewhere.
pub fn keycap(key: &str) -> String {
    keycap_on(key, cfg!(target_os = "macos"))
}
fn keycap_on(key: &str, mac: bool) -> String {
    if !mac {
        return key.replace("Cmd+", "Ctrl+");
    }
    let mut parts: Vec<_> = key.split('+').collect();
    let last = parts.pop().unwrap_or_default();
    let mut out = String::new();
    for (name, sign) in [("Ctrl", '⌃'), ("Alt", '⌥'), ("Shift", '⇧'), ("Cmd", '⌘')] {
        if parts.contains(&name) {
            out.push(sign);
        }
    }
    out + match last {
        "Comma" => ",",
        "Escape" => "Esc",
        k => k,
    }
}
pub(crate) fn icon_at(ui: &Ui, center: egui::Pos2, name: &str, color: Color32) {
    let size = Vec2::splat(Tokens::ICON);
    icons::paint(ui, Rect::from_center_size(center, size), name, color);
}
/// A square icon button.
pub(crate) fn icon_button(
    ui: &mut Ui,
    icon: &str,
    text: &str,
    key: &str,
    enabled: bool,
    active: bool,
) -> Response {
    let tk = Tokens::get(ui.ctx());
    let r = hit(ui, Vec2::splat(Tokens::CONTROL), text, enabled, active);
    let ink = if !ui.is_enabled() {
        // egui fades everything in a disabled area.
        tk.text_dim
    } else if !enabled {
        tk.disabled
    } else if active {
        tk.accent
    } else if r.hovered() || r.has_focus() {
        tk.text
    } else {
        tk.text_dim
    };
    icon_at(ui, r.rect.center(), icon, ink);
    tip(r, text, key)
}
pub(crate) fn text_width(ui: &Ui, text: &str, font: FontId) -> f32 {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER);
    galley.size().x
}
/// One line of text, cut with "…" at `width`. `align` places it around `at`. Returns the width used.
pub(crate) fn line(
    ui: &Ui,
    at: egui::Pos2,
    align: egui::Align2,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> f32 {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let galley = ui.painter().layout_job(job);
    let rect = align.anchor_size(at, galley.size());
    ui.painter().galley(rect.min, galley, color);
    rect.width()
}
/// Choices side by side in a groove: workspaces, tabs, options. Without `width` it is as wide as its names.
/// `true` when another one was chosen.
pub(crate) fn segments(
    ui: &mut Ui,
    salt: &str,
    role: Role,
    names: &[&str],
    now: &mut usize,
    width: Option<f32>,
) -> bool {
    const EDGE: f32 = 3.0;
    let tk = Tokens::get(ui.ctx());
    let font = fonts::medium(ui.ctx(), Tokens::BODY);
    let need: Vec<f32> = names
        .iter()
        .map(|n| text_width(ui, n, font.clone()) + 22.0)
        .collect();
    let total = need.iter().sum::<f32>().max(1.0);
    let size = vec2(width.unwrap_or(total + 2.0 * EDGE), Tokens::CONTROL);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, Tokens::RADIUS + 1, tk.track);
    let inner = rect.shrink(EDGE);
    let even = inner.width() / names.len().max(1) as f32;
    let even = need.iter().all(|n| *n <= even).then_some(even);
    let (before, mut x) = (*now, inner.left());
    for (i, (name, need)) in names.iter().zip(need).enumerate() {
        let w = even.unwrap_or(need * inner.width() / total);
        let cell = Rect::from_min_size(egui::pos2(x, inner.top()), vec2(w, inner.height()));
        x += w;
        let r = ui.interact(cell, ui.scope_id().with((salt, i)), Sense::click());
        let (on, enabled) = (i == before, ui.is_enabled());
        r.widget_info(|| WidgetInfo::selected(role, enabled, on, *name));
        if on {
            let shadow = egui::Shadow {
                offset: [0, 1],
                blur: 3,
                spread: 0,
                color: Color32::from_black_alpha(if tk.dark { 60 } else { 30 }),
            };
            ui.painter().add(shadow.as_shape(cell, Tokens::RADIUS - 2));
            ui.painter().rect_filled(cell, Tokens::RADIUS - 2, tk.pill);
        }
        let ink = if on || r.hovered() {
            tk.text
        } else {
            tk.text_dim
        };
        let align = egui::Align2::CENTER_CENTER;
        line(ui, cell.center(), align, name, font.clone(), ink, w - 8.0);
        focus_ring(ui, cell, &r);
        if r.clicked() {
            *now = i;
        }
    }
    *now != before
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_use_the_signs_of_the_system() {
        for (mac, search, redo) in [(true, "⌘K", "⇧⌘Z"), (false, "Ctrl+K", "Ctrl+Shift+Z")] {
            let key = |k| keycap_on(k, mac);
            assert_eq!([key("Cmd+K"), key("Cmd+Shift+Z")], [search, redo]);
            assert_eq!([key("W"), key("")], ["W", ""]);
        }
    }
}
