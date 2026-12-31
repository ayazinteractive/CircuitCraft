//! Pins and pads as a table. Enter and the arrow keys move between rows, Tab between cells; Enter on the last row
//! adds one.
use super::draft::{self, Sel};
use super::props::{self, DIRECTIONS, KINDS};
use super::{Library, apply, paste};
use crate::state::AppState;
use cc_look::Tokens;
use cc_model::*;
use cc_ui::{dock, forms};
use egui::{
    Align2, FontId, Key, Rect, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder,
    pos2, vec2,
};

const ROW: f32 = Tokens::CONTROL;
/// Title and share of the width.
const PINS: [(&str, f32); 8] = [
    ("Number", 1.0),
    ("Name", 1.6),
    ("Type", 1.6),
    ("Direction", 1.1),
    ("X (mm)", 1.0),
    ("Y (mm)", 1.0),
    ("Unit", 0.6),
    ("Pad", 0.6),
];
const PADS: [(&str, f32); 8] = [
    ("Number", 0.9),
    ("Shape", 1.6),
    ("X (mm)", 1.0),
    ("Y (mm)", 1.0),
    ("Width", 1.0),
    ("Height", 1.0),
    ("Drill", 0.9),
    ("Rotation", 0.9),
];
/// What a cell shows.
enum Cell {
    Text(String),
    Number(f64),
    Choice(&'static [&'static str], usize),
    Label(&'static str),
}
enum Edit {
    Text(String),
    Number(f64),
    Choice(usize),
}
const KIND_NAMES: [&str; 8] = {
    let mut out = [""; 8];
    let mut i = 0;
    while i < 8 {
        out[i] = KINDS[i].1;
        i += 1;
    }
    out
};

/// A table on its way from the clipboard is for the whole part, not for the cell with the keyboard.
fn paste(ui: &Ui, s: &mut AppState, p: &Project) {
    let mut asked = ui.input(|i| i.time) < s.library.pasting;
    let mut text = None;
    ui.input_mut(|i| {
        i.events.retain(|e| match e {
            egui::Event::Paste(t) if asked || paste::is_table(t) => {
                asked = false;
                text = Some(t.clone());
                false
            }
            _ => true,
        });
    });
    let Some(text) = text else { return };
    s.library.pasting = 0.0;
    let mut part = s.library.part();
    match paste::pins(&mut part, s.library.unit, &text) {
        Ok(told) => {
            s.library.edit(p, part);
            s.library.symbol.fitted = false;
            (s.notice, s.tone) = (Some(told), Some(cc_ui::shell::Tone::Good));
        }
        Err(e) => s.warn(format!("Nothing was pasted: {e}")),
    }
}
pub fn show(ui: &mut Ui, rect: Rect, s: &mut AppState, p: &Project, pads: bool) {
    if !pads {
        paste(ui, s, p);
    }
    let tk = Tokens::get(ui.ctx());
    ui.painter().rect_filled(rect, 0.0, tk.panel);
    let inner = rect.shrink2(vec2(Tokens::PAD, 4.0));
    ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let part = s.library.part();
        let pad_list = part.footprint.as_ref().map_or(&[][..], |f| &f.pads);
        let n = if pads { pad_list.len() } else { part.pins.len() };
        let (one, many) = if pads { ("Add pad", "part.pads") } else { ("Add pin", "part.pins") };
        dock::title(ui, if pads { "Pads" } else { "Pins" }, Some(n));
        let mut todo = None;
        ui.horizontal(|ui| {
            if forms::push_button(ui, one, false) {
                todo = Some(if pads { "part.pad" } else { "part.pin" });
            }
            if forms::push_button(ui, "Add several…", false) {
                todo = Some(many);
            }
            if !pads && forms::push_button(ui, "Paste a table", false) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                // What comes back is a table even if it is one line.
                s.library.pasting = ui.input(|i| i.time) + 2.0;
            }
            ui.weak("Enter goes to the next row and adds one after the last. Tab goes to the next cell.");
        });
        ui.add_space(8.0);
        let columns: &[(&str, f32)] = if pads { &PADS } else { &PINS };
        if n == 0 {
            let text = if pads {
                "The footprint has no pads. Add one, or use the footprint wizard."
            } else {
                "The part has no pins yet. Copy a table of pins in a spreadsheet and paste it here: number, name, type and direction."
            };
            dock::empty(ui, text, None);
        } else {
            let (mut new, mut refused) = (part.clone(), None);
            if rows(ui, &mut s.library, &mut new, columns, n, pads, &mut refused) {
                todo = Some(if pads { "part.pad" } else { "part.pin" });
                s.library.cell = Some((n, 0));
            }
            s.library.edit(p, new);
            if let Some(text) = refused {
                s.warn(text);
            }
        }
        if let Some(id) = todo {
            apply(s, id);
        }
    });
}
/// `true`: Enter on the last row.
fn rows(
    ui: &mut Ui,
    l: &mut Library,
    part: &mut Part,
    columns: &[(&str, f32)],
    n: usize,
    pads: bool,
    notice: &mut Option<String>,
) -> bool {
    let tk = Tokens::get(ui.ctx());
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let width = head.width() - 12.0;
    let total: f32 = columns.iter().map(|c| c.1).sum();
    let cells = |row: Rect| {
        let mut x = row.left();
        let step = move |c: &(&str, f32)| {
            let from = x;
            x += width * c.1 / total;
            Rect::from_min_max(pos2(from, row.top()), pos2(x, row.bottom()))
        };
        columns.iter().map(step).collect::<Vec<_>>()
    };
    for (c, cell) in columns.iter().zip(cells(head)) {
        let at = cell.left_center() + vec2(8.0, 0.0);
        let font = FontId::proportional(Tokens::SMALL);
        ui.painter()
            .text(at, Align2::LEFT_CENTER, c.0, font, tk.text_dim);
    }
    ui.painter()
        .hline(head.x_range(), head.bottom(), Stroke::new(1.0, tk.border));
    let mut area = ScrollArea::vertical()
        .id_salt(("part_table", pads))
        .auto_shrink([false, false]);
    let view = ui.scope_id().with(("table_view", pads));
    if let Some((row, _)) = l.cell {
        // A row that is not drawn cannot take the keyboard.
        let seen: Option<(usize, usize)> = ui.data(|d| d.get_temp(view));
        if seen.is_some_and(|(a, b)| row <= a || row + 1 >= b) {
            let half = ui.available_height() / 2.0;
            area = area.vertical_scroll_offset((row as f32 * ROW - half).max(0.0));
        }
    }
    let mut grow = false;
    area.show_rows(ui, ROW, n, |ui, range| {
        ui.data_mut(|d| d.insert_temp(view, (range.start, range.end)));
        for i in range {
            let (row, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
            let sel = if pads { Sel::Pad(i) } else { Sel::Pin(i) };
            if l.sel == Some(sel) {
                ui.painter().rect_filled(row, 0.0, tk.accent_soft);
            }
            let rects = cells(row);
            for (c, rect) in rects.iter().enumerate() {
                let Some(value) = read(part, pads, i, c) else {
                    continue;
                };
                let wanted = l.cell == Some((i, c));
                let id = ui.scope_id().with((pads, i, c));
                let out = cell(ui, id, *rect, &value, wanted, columns[c].0);
                if wanted {
                    l.cell = None;
                }
                if out.focused {
                    l.sel = Some(sel);
                }
                if let Some(e) = out.edit {
                    write(part, pads, i, c, e, notice);
                }
                match out.go {
                    Some(1) if i + 1 == n && out.enter => grow = true,
                    Some(1) if i + 1 < n => l.cell = Some((i + 1, c)),
                    Some(-1) if i > 0 => l.cell = Some((i - 1, c)),
                    _ => {}
                }
            }
        }
    });
    if l.cell.is_some() {
        ui.ctx().request_repaint();
    }
    grow
}
#[derive(Default)]
struct Out {
    focused: bool,
    edit: Option<Edit>,
    /// Up or down one row.
    go: Option<i32>,
    enter: bool,
}
fn cell(ui: &mut Ui, id: egui::Id, rect: Rect, value: &Cell, wanted: bool, name: &str) -> Out {
    let tk = Tokens::get(ui.ctx());
    let mut out = Out::default();
    let text = match value {
        Cell::Text(t) => t.clone(),
        Cell::Number(v) => v.to_string(),
        Cell::Label(t) => {
            let at = rect.left_center() + vec2(8.0, 0.0);
            let font = FontId::proportional(Tokens::BODY);
            ui.painter()
                .text(at, Align2::LEFT_CENTER, t, font, tk.text_dim);
            return out;
        }
        Cell::Choice(options, now) => {
            let mut child = ui.new_child(
                UiBuilder::new()
                    .max_rect(rect.shrink2(vec2(2.0, 1.0)))
                    .id_salt(id),
            );
            child.spacing_mut().interact_size.y = ROW - 4.0;
            let mut i = *now;
            let combo = egui::ComboBox::from_id_salt(id)
                .width(rect.width() - 6.0)
                .truncate()
                .selected_text(options.get(i).copied().unwrap_or("Other"))
                .show_ui(&mut child, |ui| {
                    for (k, o) in options.iter().enumerate() {
                        ui.selectable_value(&mut i, k, *o);
                    }
                });
            let r = combo.response;
            if wanted {
                r.request_focus();
            }
            out.focused = r.has_focus();
            out.edit = (i != *now).then_some(Edit::Choice(i));
            return out;
        }
    };
    let mut draft = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| text.clone());
    let good =
        |t: &str| !matches!(value, Cell::Number(_)) || cc_ui::number::parse(t, "mm").is_some();
    let number = matches!(value, Cell::Number(_));
    let font = if number {
        FontId::monospace(Tokens::BODY)
    } else {
        FontId::proportional(Tokens::BODY)
    };
    let bad = !good(&draft);
    let r = ui.put(
        rect.shrink2(vec2(2.0, 1.0)),
        TextEdit::singleline(&mut draft)
            .id(id)
            .font(font)
            .text_color(tk.text)
            .align(egui::Align2::LEFT_CENTER)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(6, 0))),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
    if wanted {
        r.request_focus();
    }
    if r.gained_focus() || wanted {
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        let end = egui::text::CCursor::new(draft.chars().count());
        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), end);
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), id);
    }
    let edge = if bad {
        Some(tk.error)
    } else if r.has_focus() {
        Some(tk.accent)
    } else {
        r.hovered().then_some(tk.control_border)
    };
    if let Some(color) = edge {
        let stroke = Stroke::new(1.0, color);
        let at = rect.shrink2(vec2(2.0, 1.0));
        ui.painter()
            .rect_stroke(at, Tokens::RADIUS, stroke, StrokeKind::Inside);
    }
    out.focused = r.has_focus();
    let pressed = |k| ui.input(|i| i.key_pressed(k));
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, draft));
        let step = i32::from(pressed(Key::ArrowDown)) - i32::from(pressed(Key::ArrowUp));
        out.go = Some(step).filter(|x| *x != 0);
        return out;
    }
    ui.data_mut(|d| d.remove_temp::<String>(id));
    if r.lost_focus() && !pressed(Key::Escape) {
        out.enter = pressed(Key::Enter);
        out.go = out.enter.then_some(1);
        if draft != text {
            out.edit = match value {
                Cell::Number(_) => cc_ui::number::parse(&draft, "mm").map(Edit::Number),
                _ => Some(Edit::Text(draft)),
            };
        }
    }
    out
}
fn read(part: &Part, pads: bool, row: usize, column: usize) -> Option<Cell> {
    let degrees = |a: Angle| f64::from(a.0) / 1000.0;
    if pads {
        let p = part.footprint.as_ref()?.pads.get(row)?;
        let shape = props::shape_index(&p.shape);
        return Some(match column {
            0 => Cell::Text(p.number.clone()),
            1 => Cell::Choice(props::shapes(shape), shape),
            2 => Cell::Number(p.at.x.to_mm()),
            3 => Cell::Number(p.at.y.to_mm()),
            4 => Cell::Number(p.size.x.to_mm()),
            5 => Cell::Number(p.size.y.to_mm()),
            6 => Cell::Number(p.drill.as_ref().map_or(0.0, |d| d.size.x.to_mm())),
            _ => Cell::Number(degrees(p.rot)),
        });
    }
    let p = part.pins.get(row)?;
    let has_pad = || {
        let mut pads = part.footprint.iter().flat_map(|f| &f.pads);
        pads.any(|q| q.number == p.number)
    };
    Some(match column {
        0 => Cell::Text(p.number.clone()),
        1 => Cell::Text(p.name.clone()),
        2 => Cell::Choice(&KIND_NAMES, props::kind_index(p.kind)),
        3 => Cell::Choice(&DIRECTIONS, props::direction(p.dir)),
        4 => Cell::Number(p.at.x.to_mm()),
        5 => Cell::Number(p.at.y.to_mm()),
        // Blank is a pin that every unit has.
        6 => Cell::Text(unit_letter(p.unit)),
        _ => Cell::Label(if has_pad() { "Yes" } else { "No pad" }),
    })
}
fn write(
    part: &mut Part,
    pads: bool,
    row: usize,
    column: usize,
    e: Edit,
    notice: &mut Option<String>,
) {
    let mut set = |v: f64, min: i64, to: &mut Nm| match props::valid(v, min) {
        Some(n) => *to = n,
        None => *notice = Some("That length is out of range.".into()),
    };
    if pads {
        let Some(p) = part.footprint.as_mut().and_then(|f| f.pads.get_mut(row)) else {
            return;
        };
        const LOW: i64 = -1_000_000_000;
        match (column, e) {
            (0, Edit::Text(t)) => p.number = t.trim().into(),
            (1, Edit::Choice(i)) => props::set_shape(p, i),
            (2, Edit::Number(v)) => set(v, LOW, &mut p.at.x),
            (3, Edit::Number(v)) => set(v, LOW, &mut p.at.y),
            (4, Edit::Number(v)) => set(v, 1, &mut p.size.x),
            (5, Edit::Number(v)) => set(v, 1, &mut p.size.y),
            (6, Edit::Number(v)) => {
                let mut d = Nm(0);
                set(v, 0, &mut d);
                draft::set_drill(p, Pt { x: d, y: d });
            }
            (7, Edit::Number(v)) if v.abs() <= 3600.0 => {
                p.rot = Angle(((v * 1000.0).round() as i32).rem_euclid(360_000));
            }
            _ => {}
        }
        return;
    }
    let units = part.unit_count();
    let Some(p) = part.pins.get_mut(row) else {
        return;
    };
    const LOW: i64 = -1_000_000_000;
    match (column, e) {
        (0, Edit::Text(t)) => p.number = t.trim().into(),
        (1, Edit::Text(t)) => p.name = t,
        (2, Edit::Choice(i)) => p.kind = KINDS.get(i).map_or(p.kind, |k| k.0),
        (3, Edit::Choice(i)) => p.dir = Angle(i as i32 * 90_000),
        (4, Edit::Number(v)) => set(v, LOW, &mut p.at.x),
        (5, Edit::Number(v)) => set(v, LOW, &mut p.at.y),
        (6, Edit::Text(t)) => {
            let t = t.trim().to_uppercase();
            match (0..=units).find(|u| unit_letter(*u) == t) {
                Some(u) => p.unit = u,
                None => *notice = Some(format!("The part has no unit \"{t}\".")),
            }
        }
        _ => {}
    }
}
