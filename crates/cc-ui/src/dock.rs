//! Side panels that take space next to the canvas instead of covering it.
use crate::base::{focus_ring, icon_at, line};
use crate::forms;
use cc_look::{Tokens, fonts};
use egui::{Align2, Frame, Id, Margin, Panel, Role, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};

/// Width of the docks before they are resized.
pub const LEFT: f32 = 264.0;
pub const RIGHT: f32 = 312.0;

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
        show(ui, Panel::left(id), LEFT, 200.0..=440.0, body);
    }
}
/// Resizable right dock for properties. Draws nothing while hidden.
pub fn right(ui: &mut Ui, id: &'static str, body: impl FnOnce(&mut Ui)) {
    if is_open(ui, 1) {
        show(ui, Panel::right(id), RIGHT, 250.0..=480.0, body);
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
        .show_separator_line(false)
        .frame(Frame::NONE.inner_margin(Tokens::GUTTER / 2.0))
        .show(ui, |ui| {
            // The dock keeps its size whatever is in it.
            ui.set_min_size(ui.available_size());
            surface(ui, body);
        });
}
/// A rounded sheet on the ground that fills the space left: a dock or the assistant.
pub fn surface(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let tk = Tokens::get(ui.ctx());
    let rect = ui.available_rect_before_wrap();
    let edge = Stroke::new(1.0, tk.border);
    ui.painter().rect(
        rect,
        Tokens::RADIUS_LG,
        tk.panel,
        edge,
        egui::StrokeKind::Inside,
    );
    let inside = rect.shrink2(vec2(1.0, 4.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inside), |ui| {
        ui.set_clip_rect(ui.clip_rect().intersect(inside));
        ui.spacing_mut().item_spacing.y = 0.0;
        body(ui);
    });
}
/// The place of the drawing: the space left between the docks, with the same round corners as they have.
pub fn stage<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let tk = Tokens::get(ui.ctx());
    let rect = ui.available_rect_before_wrap().shrink(Tokens::GUTTER / 2.0);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    inner.set_clip_rect(ui.clip_rect().intersect(rect));
    let out = body(&mut inner);
    // Canvases fill their whole rectangle, so the ground is painted over its corners.
    let r = f32::from(Tokens::RADIUS_LG);
    let mut mesh = egui::Mesh::default();
    for (corner, x, y) in [
        (rect.left_top(), 1.0, 1.0),
        (rect.right_top(), -1.0, 1.0),
        (rect.right_bottom(), -1.0, -1.0),
        (rect.left_bottom(), 1.0, -1.0),
    ] {
        let from = mesh.vertices.len() as u32;
        // It starts outside, over the soft edge of the canvas, and ends below the middle of the line.
        let at = |a: f32, b: f32| corner + vec2(x * a, y * b);
        let arc = (0..=12).map(|i| {
            let (s, c) = (i as f32 / 12.0 * std::f32::consts::FRAC_PI_2).sin_cos();
            at(r - (r - 0.5) * c, r - (r - 0.5) * s)
        });
        let ring = std::iter::once(at(-1.0, r)).chain(arc).chain([at(r, -1.0)]);
        mesh.colored_vertex(at(-1.0, -1.0), tk.app_bar);
        for (i, p) in (1..).zip(ring) {
            mesh.colored_vertex(p, tk.app_bar);
            if i > 1 {
                mesh.add_triangle(from, from + i - 1, from + i);
            }
        }
    }
    ui.painter().add(mesh);
    let edge = Stroke::new(1.0, tk.border);
    ui.painter()
        .rect_stroke(rect, r, edge, egui::StrokeKind::Inside);
    out
}
/// The space to leave at both sides: none inside something that already has it.
pub(crate) fn edge(ui: &Ui) -> f32 {
    if ui.max_rect().left() - ui.clip_rect().left() < 6.0 {
        Tokens::PAD
    } else {
        0.0
    }
}
/// The same for surfaces, which lie closer to the edge than text.
fn gutter(ui: &Ui) -> f32 {
    edge(ui).min(Tokens::GUTTER)
}
fn padded<R>(ui: &mut Ui, x: f32, top: i8, bottom: i8, body: impl FnOnce(&mut Ui) -> R) -> R {
    let x = x as i8;
    let margin = Margin {
        left: x,
        right: x,
        top,
        bottom,
    };
    Frame::NONE.inner_margin(margin).show(ui, body).inner
}
/// A card holds what belongs together, so that no text lies loose on a dock. There is none inside another one.
pub fn card<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let tk = Tokens::get(ui.ctx());
    let x = gutter(ui) as i8;
    Frame::NONE
        .outer_margin(Margin {
            left: x,
            right: x,
            top: 0,
            bottom: Tokens::GUTTER as i8,
        })
        .fill(tk.group)
        .stroke(Stroke::new(1.0, tk.border))
        .corner_radius(Tokens::RADIUS + 2)
        .show(ui, |ui| {
            ui.visuals_mut().panel_fill = tk.group;
            ui.set_min_width(ui.available_width());
            body(ui)
        })
        .inner
}
pub(crate) fn in_card(ui: &Ui) -> bool {
    ui.visuals().panel_fill == Tokens::get(ui.ctx()).group
}
/// Views that share a dock, side by side at its top. `true` when another one was chosen.
pub fn tabs(ui: &mut Ui, names: &[&str], now: &mut usize) -> bool {
    padded(ui, gutter(ui), 4, 8, |ui| {
        let width = Some(ui.available_width());
        crate::base::segments(ui, "dock_tabs", Role::Tab, names, now, width)
    })
}
/// Panel title with an optional count on the right.
pub fn title(ui: &mut Ui, text: &str, count: Option<usize>) {
    let tk = Tokens::get(ui.ctx());
    let pad = edge(ui) * 1.25;
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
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
/// Rows in a card of their own, right below the title of a dock, which needs no second heading.
pub fn rows(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let spaced = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        body(ui);
    };
    if in_card(ui) {
        padded(ui, edge(ui), 0, 10, spaced);
    } else {
        card(ui, |ui| padded(ui, Tokens::PAD, 10, 10, spaced));
    }
}
/// Collapsible card of rows inside a dock; remembers whether it is open.
pub fn section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    group(ui, title, |ui| rows(ui, body));
}
/// A section with lines of a list, which reach from edge to edge like those of a tree.
pub fn list_section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    group(ui, title, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        body(ui);
        ui.add_space(6.0);
    });
}
fn group(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    let id = ui.scope_id().with(("section", title));
    let inside = |ui: &mut Ui| {
        // What is in it keeps its distance to the edge of the card, as it would to that of a dock.
        let mut clip = ui.clip_rect();
        clip.min.x = clip.min.x.max(ui.max_rect().left());
        clip.max.x = clip.max.x.min(ui.max_rect().right());
        ui.set_clip_rect(clip);
        fold(ui, id, title, body);
    };
    if in_card(ui) {
        inside(ui);
    } else {
        card(ui, inside);
    }
}
fn fold(ui: &mut Ui, id: Id, title: &str, body: impl FnOnce(&mut Ui)) {
    let tk = Tokens::get(ui.ctx());
    let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(true);
    let pad = edge(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let r = ui.interact(rect, id.with("head"), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, open, title));
    if r.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    focus_ring(ui, rect.shrink(2.0), &r);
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
    padded(ui, gutter(ui), 0, 8, |ui| {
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
    let inside = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = Tokens::GAP;
        if !text.is_empty() {
            let text = egui::RichText::new(text).color(tk.text_dim);
            ui.add(egui::Label::new(text).wrap());
        }
        button.is_some_and(|b| forms::push_button(ui, b, false))
    };
    if in_card(ui) {
        padded(ui, edge(ui), 2, 8, inside)
    } else {
        card(ui, |ui| padded(ui, Tokens::PAD, 10, 12, inside))
    }
}
/// A tinted strip with an icon in a warning, error or success color, for messages inside a dock or a window.
pub fn note(ui: &mut Ui, tone: crate::shell::Tone, text: &str) {
    let (icon, ink) = crate::shell::tone(ui, tone);
    let x = gutter(ui);
    padded(ui, x, 0, if x > 0.0 { 6 } else { 0 }, |ui| {
        Frame::NONE
            .fill(ink.gamma_multiply(0.1))
            .corner_radius(Tokens::RADIUS)
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), Sense::hover());
                    icon_at(ui, rect.center(), icon, ink);
                    ui.add(egui::Label::new(text).wrap());
                });
            });
    });
}
/// What a view shows, on a small plate in its corner so that it stays readable over the drawing.
pub fn caption(ui: &Ui, view: egui::Rect, text: &str) {
    let tk = Tokens::get(ui.ctx());
    let p = ui.painter_at(view);
    let font = fonts::medium(ui.ctx(), Tokens::SMALL);
    let text = p.layout_no_wrap(text.into(), font, tk.text_dim);
    let at = view.left_top() + egui::Vec2::splat(Tokens::PAD);
    let back = egui::Rect::from_min_size(at, text.size() + vec2(20.0, 10.0));
    plate(&p, &tk, back);
    p.galley(at + vec2(10.0, 5.0), text, tk.text_dim);
}
/// A short text in the middle of an empty view: what is missing, or what to do next.
pub fn placeholder(ui: &Ui, view: egui::Rect, icon: &str, text: &str, ink: egui::Color32) {
    let tk = Tokens::get(ui.ctx());
    let p = ui.painter_at(view);
    let width = (view.width() - 88.0).clamp(60.0, 340.0);
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), fonts::body(), tk.text_dim, width);
    job.halign = egui::Align::Center;
    let text = p.layout_job(job);
    let size = vec2(text.size().x + 48.0, text.size().y + 86.0);
    let back = egui::Rect::from_center_size(view.center(), size);
    plate(&p, &tk, back);
    let at = back.center_top() + vec2(0.0, 36.0);
    p.circle_filled(at, 18.0, ink.gamma_multiply(0.12));
    icon_at(ui, at, icon, ink);
    p.galley(back.center_top() + vec2(0.0, 66.0), text, tk.text_dim);
}
/// `placeholder` for more than a text: the ground of a few words and a button over an empty canvas.
pub fn on_canvas(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let tk = Tokens::get(ui.ctx());
    Frame::NONE
        .fill(tk.panel)
        .stroke(Stroke::new(1.0, tk.border))
        .corner_radius(Tokens::RADIUS_LG)
        .inner_margin(24)
        .show(ui, |ui| {
            ui.set_width(320.0);
            ui.vertical_centered(body);
        });
}
fn plate(p: &egui::Painter, tk: &Tokens, rect: egui::Rect) {
    let edge = Stroke::new(1.0, tk.border);
    let inside = egui::StrokeKind::Inside;
    let round = (rect.height() / 2.0).min(f32::from(Tokens::RADIUS_LG));
    p.rect(rect, round, tk.panel, edge, inside);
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
