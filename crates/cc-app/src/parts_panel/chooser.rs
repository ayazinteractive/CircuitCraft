//! A footprint field that opens a searchable list of all installed footprints.
use super::{Latest, line, mark};
use cc_look::Tokens;
use cc_ui::dock;
use egui::{
    CornerRadius, Popup, PopupCloseBehavior, ScrollArea, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

const ROW: f32 = 24.0;
#[derive(Default)]
pub(crate) struct Chooser {
    query: String,
    asked: String,
    search: Latest<Vec<String>>,
    found: Vec<String>,
}
/// Shows the footprint `now`; returns the one the user picked. `fits` are listed while nothing is typed.
pub(crate) fn chooser(
    ui: &mut Ui,
    c: &mut Chooser,
    part: &str,
    now: &str,
    fits: &[String],
) -> Option<String> {
    let tk = Tokens::get(ui.ctx());
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, Tokens::CONTROL), Sense::hover());
    let id = ui.scope_id().with(("footprint", part));
    let r = ui.interact(rect, id, Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Footprint"));
    let edge = if r.has_focus() {
        tk.accent
    } else {
        tk.control_border
    };
    let fill = if r.hovered() {
        tk.hover
    } else {
        tk.control_fill
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(Tokens::RADIUS),
        fill,
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    let (text, ink) = match now.split_once(':') {
        _ if now.is_empty() => ("Choose a footprint", tk.text_dim),
        Some((_, name)) => (name, tk.text),
        None => (now, tk.text),
    };
    let g = line(ui, text, Tokens::BODY, ink, width - 34.0);
    let y = rect.center().y - g.size().y / 2.0;
    ui.painter().galley(pos2(rect.left() + 8.0, y), g, ink);
    let arrow = pos2(rect.right() - 14.0, rect.center().y);
    mark(ui, arrow, "chevron_down", tk.text_dim);
    let hint = if now.is_empty() { "Footprint" } else { now };
    let r = r.on_hover_text(hint);

    let mut picked = None;
    Popup::menu(&r)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .width(width.max(320.0))
        .show(|ui| {
            ui.set_width(width.max(320.0));
            dock::filter(ui, "Search all footprints", &mut c.query);
            let query = c.query.trim().to_lowercase();
            if query != c.asked {
                c.asked.clone_from(&query);
                if query.is_empty() {
                    c.search = Latest::default();
                    c.found.clear();
                } else {
                    c.search.ask(ui.ctx(), move || {
                        let index = cc_library::shared();
                        let hits = index.iter().flat_map(|x| x.search_footprints(&query, 2000));
                        hits.map(Into::into).collect()
                    });
                }
            }
            if let Some(found) = c.search.poll() {
                c.found = found;
            }
            let list = if c.asked.is_empty() { fits } else { &c.found };
            if list.is_empty() {
                let text = if c.search.busy() {
                    "Searching…"
                } else if cc_library::shared().is_none_or(|x| x.footprints.is_empty()) {
                    "No installed footprint libraries were found."
                } else if c.asked.is_empty() {
                    "The part suggests no footprint. Type to search all of them."
                } else {
                    "No footprint matches."
                };
                dock::empty(ui, text, None);
                return;
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical()
                .id_salt("footprints")
                .max_height(ROW * 10.0)
                .auto_shrink([false, true])
                .show_rows(ui, ROW, list.len(), |ui, range| {
                    for f in list.get(range).unwrap_or_default() {
                        let size = vec2(ui.available_width(), ROW);
                        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
                        r.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::ListItem, true, f == now, f)
                        });
                        if f == now {
                            ui.painter().rect_filled(rect, 4.0, tk.accent_soft);
                        } else if r.hovered() || r.has_focus() {
                            ui.painter().rect_filled(rect, 4.0, tk.hover);
                        }
                        let name = f.split_once(':').map_or(f.as_str(), |x| x.1);
                        let g = line(ui, name, Tokens::BODY, tk.text, rect.width() - 16.0);
                        let y = rect.center().y - g.size().y / 2.0;
                        ui.painter().galley(pos2(rect.left() + 8.0, y), g, tk.text);
                        if r.on_hover_text(f).clicked() {
                            picked = Some(f.clone());
                            ui.close();
                        }
                    }
                });
        });
    picked
}
