//! A footprint field that opens a searchable list of all installed footprints.
use super::{Latest, line, mark};
use cc_look::Tokens;
use cc_ui::dock;
use egui::{
    CornerRadius, Key, Modifiers, Popup, PopupCloseBehavior, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, pos2, style::ScrollAnimation, vec2,
};

const ROW: f32 = 24.0;
#[derive(Default)]
pub(crate) struct Chooser {
    query: String,
    asked: String,
    search: Latest<Vec<String>>,
    found: Vec<String>,
    /// The row that Enter takes.
    at: usize,
}
/// Lower is better: for a capacitor "1206" means C_1206_3216Metric rather than Speaker_CMR-1206S or R_1206.
/// `start` is "c_".
fn rank(id: &str, query: &str, start: &str) -> (usize, bool, usize) {
    let id = id.to_lowercase();
    let part_of_a_word = |w: &&str| !id.split([':', '_', '-']).any(|x| x == *w);
    let partial = query.split_whitespace().filter(part_of_a_word).count();
    let name = id.split_once(':').map_or(id.as_str(), |x| x.1);
    (partial, !name.starts_with(start), id.len())
}
/// Shows the footprint `now`; returns the one the user picked. The part is its id and its designator letter; `fits` are listed while nothing is typed.
pub(crate) fn chooser(
    ui: &mut Ui,
    c: &mut Chooser,
    (part, prefix): (&str, &str),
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
    if r.clicked() {
        // The search is typed at once, without another click.
        dock::focus_filter(ui.ctx());
        c.at = 0;
    }
    Popup::menu(&r)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .width(width.max(320.0))
        .show(|ui| {
            ui.set_width(width.max(320.0));
            // Taken before the field sees them.
            let [up, down, enter] = [Key::ArrowUp, Key::ArrowDown, Key::Enter]
                .map(|k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k)));
            if dock::filter(ui, "Search all footprints", &mut c.query) {
                c.at = 0;
            }
            let query = c.query.trim().to_lowercase();
            if query != c.asked {
                c.asked.clone_from(&query);
                if query.is_empty() {
                    c.search = Latest::default();
                    c.found.clear();
                } else {
                    let start = format!("{prefix}_").to_lowercase();
                    c.search.ask(ui.ctx(), move || {
                        let index = cc_library::shared();
                        let hits = index.iter().flat_map(|x| x.search_footprints(&query, 2000));
                        let mut hits: Vec<String> = hits.map(Into::into).collect();
                        hits.sort_by_cached_key(|id| rank(id, &query, &start));
                        hits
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
            c.at = (c.at + usize::from(down)).saturating_sub(usize::from(up));
            c.at = c.at.min(list.len() - 1);
            if enter && !c.search.busy() {
                picked = list.get(c.at).cloned();
                ui.close();
            }
            let at = c.at;
            ScrollArea::vertical()
                .id_salt("footprints")
                .max_height(ROW * 10.0)
                // Otherwise the menu keeps the height it had while it was empty.
                .min_scrolled_height(ROW * 10.0)
                .auto_shrink([false, true])
                .show_viewport(ui, |ui, view| {
                    // Every row has the same height, so only the visible ones are laid out.
                    let origin = ui.max_rect().top();
                    ui.set_height(ROW * list.len() as f32);
                    if up || down {
                        let x = ui.max_rect().x_range();
                        let y = origin + at as f32 * ROW;
                        let row = Rect::from_x_y_ranges(x, y..=y + ROW);
                        ui.scroll_to_rect_animation(row, None, ScrollAnimation::none());
                    }
                    let first = (view.top() / ROW).max(0.0) as usize;
                    let last = ((view.bottom() / ROW).ceil().max(0.0) as usize).min(list.len());
                    ui.add_space(first as f32 * ROW);
                    for i in first..last {
                        let Some(f) = list.get(i) else { break };
                        let size = vec2(ui.available_width(), ROW);
                        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
                        r.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::ListItem, true, f == now, f)
                        });
                        if f == now {
                            ui.painter().rect_filled(rect, 4.0, tk.accent_soft);
                        } else if i == at || r.hovered() || r.has_focus() {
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
