//! A table with a fixed header and columns that sort.
use crate::base::{focus_ring, line};
use cc_look::{Tokens, fonts};
use egui::{Align2, Id, Role, ScrollArea, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};

#[derive(Clone, Copy, Debug)]
pub struct Column<'a> {
    pub title: &'a str,
    /// Share of the width, relative to the other columns.
    pub share: f32,
    /// Numbers, aligned right in the monospace face.
    pub number: bool,
}
/// Shows `rows` and returns the index of the clicked one. A click on a header sorts, a second one reverses.
/// The order lives in memory under `id`; numbers sort by value, everything else by text.
pub fn table(
    ui: &mut Ui,
    id: &str,
    columns: &[Column],
    rows: &[Vec<String>],
    selected: Option<usize>,
) -> Option<usize> {
    if crate::dock::in_card(ui) {
        rows_of(ui, id, columns, rows, selected)
    } else {
        crate::dock::card(ui, |ui| rows_of(ui, id, columns, rows, selected))
    }
}
fn rows_of(
    ui: &mut Ui,
    id: &str,
    columns: &[Column],
    rows: &[Vec<String>],
    selected: Option<usize>,
) -> Option<usize> {
    let tk = Tokens::get(ui.ctx());
    let key = Id::unique(("cc_table", id));
    let mut sort = ui
        .data(|d| d.get_temp::<Option<(usize, bool)>>(key))
        .flatten();
    let total: f32 = columns.iter().map(|c| c.share).sum::<f32>().max(0.01);
    let width = ui.available_width();
    // The text of the first and the last column stands on the margins of a dock.
    let side = (crate::dock::edge(ui) - 8.0).max(0.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    let cells = |rect: egui::Rect| {
        let mut x = rect.left() + side;
        columns.iter().enumerate().map(move |(i, c)| {
            let w = (width - 2.0 * side) * c.share / total;
            x += w;
            let min = pos2(x - w, rect.top());
            (i, c, egui::Rect::from_min_size(min, vec2(w, rect.height())))
        })
    };
    let (head, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
    for (i, c, cell) in cells(head) {
        let r = ui.interact(cell, key.with(i), Sense::click());
        let on = sort.is_some_and(|s| s.0 == i);
        r.widget_info(|| WidgetInfo::selected(Role::ColumnHeader, true, on, c.title));
        if r.clicked() {
            sort = Some((i, on && !sort.is_some_and(|s| s.1)));
            ui.data_mut(|d| d.insert_temp(key, sort));
        }
        let ink = if on || r.hovered() {
            tk.text
        } else {
            tk.text_dim
        };
        let font = fonts::medium(ui.ctx(), Tokens::SMALL);
        let used = text(ui, cell, c, c.title, font, ink);
        if let Some((_, down)) = sort.filter(|_| on) {
            let x = if c.number {
                cell.right() - 8.0 - used - 10.0
            } else {
                cell.left() + 8.0 + used + 10.0
            };
            let at = egui::Rect::from_center_size(pos2(x, cell.center().y), vec2(10.0, 10.0));
            let icon = if down { "chevron_down" } else { "chevron_up" };
            cc_look::icons::paint(ui, at, icon, tk.text_dim);
        }
        focus_ring(ui, cell, &r);
    }
    ui.painter()
        .hline(head.x_range(), head.bottom(), Stroke::new(1.0, tk.border));
    let mut order: Vec<usize> = (0..rows.len()).collect();
    if let Some((column, down)) = sort {
        let number = columns.get(column).is_some_and(|c| c.number);
        order.sort_by(|a, b| {
            let cell = |i: &usize| rows.get(*i).and_then(|r| r.get(column));
            let (a, b) = (cell(a), cell(b));
            let order = if number {
                let v = |s: Option<&String>| {
                    let s = s.map(|s| s.trim_start_matches('−')).unwrap_or_default();
                    crate::number::parse(s, "").unwrap_or(f64::NEG_INFINITY)
                };
                v(a).total_cmp(&v(b))
            } else {
                a.map(|s| s.to_lowercase())
                    .cmp(&b.map(|s| s.to_lowercase()))
            };
            if down { order.reverse() } else { order }
        });
    }
    let mut clicked = None;
    ScrollArea::vertical()
        .id_salt(key)
        .auto_shrink([false, true])
        .show_rows(ui, Tokens::ROW + 2.0, rows.len(), |ui, range| {
            for i in order.get(range).unwrap_or_default() {
                let Some(row) = rows.get(*i) else { continue };
                let size = vec2(width, Tokens::ROW + 2.0);
                let (rect, r) = ui.allocate_exact_size(size, Sense::click());
                let on = selected == Some(*i);
                r.widget_info(|| WidgetInfo::selected(Role::Row, true, on, row.join(", ")));
                crate::base::surface(ui, rect, &r, true, on);
                for (n, c, cell) in cells(rect) {
                    let value = row.get(n).map_or("", String::as_str);
                    let font = if c.number {
                        fonts::mono()
                    } else {
                        fonts::body()
                    };
                    text(ui, cell, c, value, font, tk.text);
                }
                if r.clicked() {
                    clicked = Some(*i);
                }
            }
        });
    clicked
}
fn text(
    ui: &Ui,
    cell: egui::Rect,
    c: &Column,
    text: &str,
    font: egui::FontId,
    ink: egui::Color32,
) -> f32 {
    let (at, align) = if c.number {
        (cell.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER)
    } else {
        (cell.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER)
    };
    line(ui, at, align, text, font, ink, cell.width() - 16.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::test::{click, frame};
    #[test]
    fn a_click_on_the_header_sorts_and_rows_keep_their_index() {
        let ctx = egui::Context::default();
        let columns = [
            Column {
                title: "Net",
                share: 1.0,
                number: false,
            },
            Column {
                title: "Length",
                share: 1.0,
                number: true,
            },
        ];
        let rows = [["b", "9"], ["a", "10"], ["c", "2.5"]].map(|r| r.map(String::from).to_vec());
        let mut got = None;
        let mut show = |ui: &mut Ui| {
            got = table(ui, "t", &columns, &rows, None).or(got);
            got
        };
        let first = pos2(50.0, 40.0);
        let mut at = |pos| {
            click(&ctx, pos, |ui| {
                show(ui);
            });
            let mut out = None;
            frame(&ctx, vec![], |ui| out = show(ui));
            out
        };
        assert_eq!(at(first), Some(0));
        at(pos2(50.0, 10.0));
        assert_eq!(at(first), Some(1));
        at(pos2(250.0, 10.0));
        assert_eq!(at(first), Some(2), "numbers sort by value");
        at(pos2(250.0, 10.0));
        assert_eq!(at(first), Some(1), "a second click reverses");
    }
}
