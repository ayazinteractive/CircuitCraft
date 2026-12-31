//! Side panels that take space next to the canvas instead of covering it.
use crate::base::{focus_ring, icon_at, line};
use crate::forms;
use cc_look::{Tokens, fonts};
use egui::{Align2, Frame, Id, Margin, Panel, Role, Sense, Ui, WidgetInfo, pos2, vec2};

fn frame(ui: &Ui) -> Frame {
    Frame::NONE
        .fill(Tokens::get(ui.ctx()).panel)
        .inner_margin(Margin::ZERO)
}
fn open_id() -> Id {
    Id::unique("cc_docks_open")
}
/// Shows or hides the left and the right dock of every workspace.
pub fn set_open(ctx: &egui::Context, open: [bool; 2]) {
    ctx.data_mut(|d| d.insert_temp(open_id(), open));
}
fn is_open(ui: &Ui, side: usize) -> bool {
    ui.data(|d| d.get_temp::<[bool; 2]>(open_id()))
        .is_none_or(|o| o[side])
}
/// Resizable left dock. The caller draws its content from the top. Draws nothing while hidden.
pub fn left(ui: &mut Ui, id: &'static str, body: impl FnOnce(&mut Ui)) {
    if is_open(ui, 0) {
        show(ui, Panel::left(id), 240.0, 180.0..=420.0, body);
    }
}
/// Resizable right dock for properties. Draws nothing while hidden.
pub fn right(ui: &mut Ui, id: &'static str, body: impl FnOnce(&mut Ui)) {
    if is_open(ui, 1) {
        show(ui, Panel::right(id), 280.0, 220.0..=460.0, body);
    }
}
fn show(
    ui: &mut Ui,
    panel: Panel,
    width: f32,
    range: std::ops::RangeInclusive<f32>,
    body: impl FnOnce(&mut Ui),
) {
    panel
        .default_size(width)
        .size_range(range)
        .frame(frame(ui))
        .show(ui, |ui| {
            // The dock keeps its size whatever is in it.
            ui.set_min_size(ui.available_size());
            ui.spacing_mut().item_spacing.y = 0.0;
            body(ui);
        });
}
/// The space to leave at both sides: none inside something that already has it.
pub(crate) fn edge(ui: &Ui) -> f32 {
    if ui.max_rect().left() - ui.clip_rect().left() < 6.0 {
        Tokens::PAD
    } else {
        0.0
    }
}
fn padded<R>(ui: &mut Ui, top: i8, bottom: i8, body: impl FnOnce(&mut Ui) -> R) -> R {
    let x = edge(ui) as i8;
    let margin = Margin {
        left: x,
        right: x,
        top,
        bottom,
    };
    Frame::NONE.inner_margin(margin).show(ui, body).inner
}
/// Views that share a dock, side by side at its top. `true` when another one was chosen.
pub fn tabs(ui: &mut Ui, names: &[&str], now: &mut usize) -> bool {
    let before = *now;
    padded(ui, 6, 6, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (i, name) in names.iter().enumerate() {
                if crate::base::tab(ui, name, i == before, 24.0).clicked() {
                    *now = i;
                }
            }
        });
    });
    *now != before
}
/// Panel title with an optional count on the right.
pub fn title(ui: &mut Ui, text: &str, count: Option<usize>) {
    let tk = Tokens::get(ui.ctx());
    let pad = edge(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    let mut right = rect.right() - pad;
    if let Some(n) = count {
        let at = pos2(right, rect.center().y);
        let font = egui::FontId::proportional(Tokens::SMALL);
        let n = n.to_string();
        right -= line(ui, at, Align2::RIGHT_CENTER, &n, font, tk.text_dim, 80.0) + 8.0;
    }
    let at = pos2(rect.left() + pad, rect.center().y);
    let font = fonts::semibold(ui.ctx(), Tokens::HEADING);
    let room = right - at.x;
    line(ui, at, Align2::LEFT_CENTER, text, font, tk.text, room);
}
/// Rows right below the title of a dock, which needs no second heading.
pub fn rows(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    padded(ui, 0, 10, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        body(ui);
    });
}
/// Collapsible group of rows inside a dock; remembers whether it is open.
pub fn section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    group(ui, title, |ui| rows(ui, body));
}
/// A section with lines of a list, which reach from edge to edge like those of a tree.
pub fn list_section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    group(ui, title, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        body(ui);
        ui.add_space(10.0);
    });
}
fn group(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    let tk = Tokens::get(ui.ctx());
    let id = ui.scope_id().with(("section", title));
    let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(true);
    let pad = edge(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let r = ui.interact(rect, id.with("head"), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, open, title));
    if r.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    focus_ring(ui, rect.shrink(2.0), &r);
    ui.painter().hline(
        rect.x_range(),
        rect.top(),
        egui::Stroke::new(1.0, tk.border),
    );
    let ink = if r.hovered() { tk.text } else { tk.text_dim };
    let at = pos2(rect.left() + pad, rect.center().y);
    let font = fonts::semibold(ui.ctx(), Tokens::BODY);
    let room = rect.width() - 2.0 * pad - 20.0;
    line(ui, at, Align2::LEFT_CENTER, title, font, tk.text, room);
    let icon = if open {
        "chevron_down"
    } else {
        "chevron_right"
    };
    let center = pos2(rect.right() - pad - 6.0, rect.center().y);
    let small = egui::Rect::from_center_size(center, egui::Vec2::splat(12.0));
    cc_look::icons::paint(ui, small, icon, ink);
    if open {
        ui.push_id(id, body);
    }
}
/// Filter field that reports a change on every keystroke.
pub fn filter(ui: &mut Ui, hint: &str, text: &mut String) -> bool {
    padded(ui, 0, 8, |ui| {
        let r = forms::search_field(ui, hint, text);
        if ui.data_mut(|d| d.remove_temp::<bool>(focus_id())).is_some() {
            r.request_focus();
            // Typing replaces the search before this one.
            forms::select_all(ui, r.id, text);
        }
        r.changed()
    })
}
fn focus_id() -> Id {
    Id::unique("cc_focus_filter")
}
/// The next filter field that is drawn gets the keyboard.
pub fn focus_filter(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(focus_id(), true));
}
/// Shown when a list or view is empty: what to do next, and a button for it.
pub fn empty(ui: &mut Ui, text: &str, button: Option<&str>) -> bool {
    let tk = Tokens::get(ui.ctx());
    padded(ui, 4, 12, |ui| {
        ui.spacing_mut().item_spacing.y = Tokens::GAP;
        let text = egui::RichText::new(text).color(tk.text_dim);
        ui.add(egui::Label::new(text).wrap());
        button.is_some_and(|b| forms::push_button(ui, b, false))
    })
}
/// A line with an icon in a warning, error or success color, for messages inside a dock or a window.
pub fn note(ui: &mut Ui, tone: crate::shell::Tone, text: &str) {
    let (icon, ink) = crate::shell::tone(ui, tone);
    padded(ui, 4, 4, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), Sense::hover());
            icon_at(ui, rect.center(), icon, ink);
            ui.add(egui::Label::new(text).wrap());
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::test::{click, frame};
    #[test]
    fn docks_hide_and_sections_fold() {
        let ctx = egui::Context::default();
        let shown = || {
            let (mut docks, mut rows) = (0, 0);
            frame(&ctx, vec![], |ui| draw(ui, &mut docks, &mut rows));
            (docks, rows)
        };
        fn draw(ui: &mut Ui, docks: &mut i32, rows: &mut i32) {
            left(ui, "l", |ui| {
                *docks += 1;
                section(ui, "Parts", |_| *rows += 1);
            });
            right(ui, "r", |_| *docks += 1);
        }
        assert_eq!(shown(), (2, 1));
        let fold = || click(&ctx, pos2(40.0, 16.0), |ui| draw(ui, &mut 0, &mut 0));
        fold();
        set_open(&ctx, [true, false]);
        assert_eq!(shown(), (1, 0));
        fold();
        assert_eq!(shown(), (1, 1));
    }
}
