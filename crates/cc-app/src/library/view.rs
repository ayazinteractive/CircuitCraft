//! The part list, the symbol and footprint views, and the form.
use super::draft::{self, Draft, Sel};
use super::{Library, Tool, apply, import, list};
use crate::state::AppState;
use cc_canvas::{View, board, schematic};
use cc_look::{EdaTokens, Tokens};
use cc_model::*;
use cc_ui::forms::{Action, check_row, choice_row, info_row, text_row, tool_panel};
use cc_ui::tree::{self, Row};
use egui::{Align2, FontId, Key, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, UiBuilder};
use std::collections::BTreeMap;

/// Lengths typed by the user stay within one metre, so arithmetic on them is safe.
const MAX: i64 = 1_000_000_000;
const KINDS: [(PinKind, &str); 8] = [
    (PinKind::Input, "Input"),
    (PinKind::Output, "Output"),
    (PinKind::Bidirectional, "Bidirectional"),
    (PinKind::Passive, "Passive"),
    (PinKind::PowerIn, "Power input"),
    (PinKind::PowerOut, "Power output"),
    (PinKind::OpenCollector, "Open collector"),
    (PinKind::NoConnect, "Not connected"),
];
const DIRECTIONS: [&str; 4] = ["Right", "Up", "Left", "Down"];
const SHAPES: [&str; 5] = ["Round", "Rectangle", "Oval", "Rounded rectangle", "Polygon"];

fn length_row(ui: &mut egui::Ui, label: &str, v: &mut Nm, min: i64, notice: &mut Option<String>) {
    let mut text = v.to_mm().to_string();
    if !text_row(ui, label, &mut text) {
        return;
    }
    match cc_geom::units::parse_length(&text) {
        Some(n) if (min..=MAX).contains(&n.0) => *v = n,
        _ => {
            *notice = Some(format!(
                "{label}: \"{text}\" is not a valid length. Type millimetres or a unit, such as 1.27 or 50mil."
            ));
        }
    }
}
fn part_rows(ui: &mut egui::Ui, p: &mut Part, notice: &mut Option<String>) {
    text_row(ui, "Name", &mut p.name);
    text_row(ui, "Prefix", &mut p.prefix);
    let mut value = p.fields.get("value").cloned().unwrap_or_default();
    if text_row(ui, "Value", &mut value) {
        p.fields.insert("value".into(), value);
    }
    let mut element = p.spice.as_ref().map_or(String::new(), |m| m.element.into());
    if text_row(ui, "SPICE type", &mut element) {
        let mut letters = element.trim().chars();
        match (letters.next(), letters.next()) {
            (None, _) => p.spice = None,
            (Some(c), None) => match &mut p.spice {
                Some(m) => m.element = c,
                None => {
                    p.spice = Some(SpiceModel {
                        element: c,
                        nodes: p.pins.iter().map(|x| x.number.clone()).collect(),
                        card: None,
                    });
                }
            },
            _ => *notice = Some("SPICE type is one letter, such as R, D, Q or X.".into()),
        }
    }
    if let Some(m) = &mut p.spice {
        let mut nodes = m.nodes.join(" ");
        if text_row(ui, "Nodes", &mut nodes) {
            m.nodes = nodes.split_whitespace().map(Into::into).collect();
        }
        // One row per card line and an empty one to add the next; clearing a row removes the line.
        let card = m.card.clone().unwrap_or_default();
        let mut lines: Vec<String> = card.lines().map(Into::into).collect();
        lines.push(String::new());
        let mut changed = false;
        for (i, line) in lines.iter_mut().enumerate() {
            changed |= text_row(ui, &format!("Card {}", i + 1), line);
        }
        if changed {
            lines.retain(|x| !x.trim().is_empty());
            m.card = (!lines.is_empty()).then(|| lines.join("\n"));
        }
    }
    let mut name = p
        .footprint
        .as_ref()
        .map_or(String::new(), |f| f.name.clone());
    if text_row(ui, "Footprint", &mut name) && (p.footprint.is_some() || !name.is_empty()) {
        p.footprint.get_or_insert_default().name = name;
    }
    if let Some(f) = &mut p.footprint {
        length_row(ui, "Height", &mut f.height, 0, notice);
    }
}
fn pin_rows(ui: &mut egui::Ui, p: &mut Pin, notice: &mut Option<String>) {
    text_row(ui, "Number", &mut p.number);
    text_row(ui, "Name", &mut p.name);
    let mut i = KINDS.iter().position(|k| k.0 == p.kind).unwrap_or(0);
    if choice_row(ui, "Kind", &KINDS.map(|k| k.1), &mut i)
        && let Some(k) = KINDS.get(i)
    {
        p.kind = k.0;
    }
    let turn = p.dir.0.rem_euclid(360_000);
    // An angle between the four directions shows as an empty choice.
    let mut i = if turn % 90_000 == 0 {
        (turn / 90_000) as usize
    } else {
        DIRECTIONS.len()
    };
    if choice_row(ui, "Direction", &DIRECTIONS, &mut i) {
        p.dir = Angle(i as i32 * 90_000);
    }
    length_row(ui, "X", &mut p.at.x, -MAX, notice);
    length_row(ui, "Y", &mut p.at.y, -MAX, notice);
}
fn pad_rows(ui: &mut egui::Ui, p: &mut Pad, notice: &mut Option<String>) {
    text_row(ui, "Number", &mut p.number);
    let old = match &p.shape {
        PadShape::Round => 0,
        PadShape::Rect => 1,
        PadShape::Oval => 2,
        PadShape::RoundRect { .. } => 3,
        PadShape::Polygon(_) => 4,
    };
    let mut i = old;
    let shapes = SHAPES.get(..old.max(3) + 1).unwrap_or(&SHAPES);
    if choice_row(ui, "Shape", shapes, &mut i) {
        p.shape = match i {
            0 => PadShape::Round,
            1 => PadShape::Rect,
            2 => PadShape::Oval,
            3 => PadShape::RoundRect {
                radius: Nm(p.size.x.min(p.size.y).0 / 4),
            },
            _ => p.shape.clone(),
        };
    }
    if let PadShape::RoundRect { radius } = &mut p.shape {
        length_row(ui, "Radius", radius, 0, notice);
    }
    length_row(ui, "Width", &mut p.size.x, 0, notice);
    length_row(ui, "Height", &mut p.size.y, 0, notice);
    let old = p.drill.as_ref().map_or(Pt::default(), |d| d.size);
    let mut new = old;
    length_row(ui, "Drill", &mut new.x, 0, notice);
    if old.x == old.y {
        new.y = new.x;
    }
    if p.drill.is_some() {
        length_row(ui, "Drill height", &mut new.y, 0, notice);
    }
    if new != old {
        draft::set_drill(p, new);
    }
    if let Some(d) = &mut p.drill {
        check_row(ui, "Plated", &mut d.plated);
    }
    length_row(ui, "X", &mut p.at.x, -MAX, notice);
    length_row(ui, "Y", &mut p.at.y, -MAX, notice);
}
fn form(ui: &mut egui::Ui, s: &mut AppState, p: &Project) {
    if let Some(mut path) = s.library.import.clone() {
        let act = tool_panel(ui, "folder", "Import KiCad library", |ui| {
            text_row(ui, "Path", &mut path);
            info_row(ui, "Files", ".kicad_sym, .kicad_mod");
        });
        s.library.import = Some(path.clone());
        match act {
            Some(Action::Cancel) => s.library.import = None,
            Some(_) => import(s, &path),
            None => {}
        }
        return;
    }
    let mut part = s.library.part();
    let sel = s.library.sel;
    let (icon, title) = match sel {
        Some(Sel::Pin(_)) => ("part", "Pin"),
        Some(Sel::Pad(_)) => ("footprint", "Pad"),
        Some(Sel::Shape(_)) => ("outline", "Body line"),
        None => ("component", "Part"),
    };
    let notice = &mut s.notice;
    // The text typed for one item must not appear in the fields of the next one.
    let act = ui
        .push_id(format!("{sel:?}"), |ui| {
            tool_panel(ui, icon, title, |ui| match sel {
                None => part_rows(ui, &mut part, notice),
                Some(Sel::Pin(i)) => {
                    if let Some(x) = part.pins.get_mut(i) {
                        pin_rows(ui, x, notice);
                    }
                }
                Some(Sel::Pad(i)) => {
                    let pads = part.footprint.as_mut().map(|f| &mut f.pads);
                    if let Some(x) = pads.and_then(|v| v.get_mut(i)) {
                        pad_rows(ui, x, notice);
                    }
                }
                Some(Sel::Shape(i)) => {
                    if let Some(x) = part.drawings.get_mut(i) {
                        length_row(ui, "Line width", &mut x.width, 0, notice);
                    }
                }
            })
        })
        .inner;
    s.library.edit(p, part);
    match act {
        Some(Action::Cancel) => {
            let Some(d) = s.library.drafts.last() else {
                return;
            };
            if d.dirty() && d.base != Part::default() {
                let base = d.base.clone();
                if let Some(d) = s.library.drafts.last_mut() {
                    d.undo.push(std::mem::replace(&mut d.part, base));
                    d.redo.clear();
                }
                s.notice = Some("Changes discarded. Undo brings them back.".into());
            }
            s.library.sel = None;
        }
        Some(Action::Apply) => apply(s, "part.save"),
        Some(Action::Done) => {
            apply(s, "part.save");
            s.library.sel = None;
        }
        None => {}
    }
}

fn rows(l: &Library, p: &Project) -> Vec<Row> {
    let query = l.query.trim().to_lowercase();
    let open = l.drafts.last();
    let mut out = Vec::new();
    let mut group = |label: &str, items: Vec<(String, String, bool)>| {
        let items: Vec<_> = items
            .into_iter()
            .filter(|x| x.1.to_lowercase().contains(&query))
            .collect();
        if items.is_empty() {
            return;
        }
        let row = |id: String, label: String, depth, selected| Row {
            id,
            label,
            icon: if depth == 0 { "library" } else { "part" }.into(),
            depth,
            open: None,
            visible: None,
            selected,
        };
        out.push(row(format!("group:{label}"), label.into(), 0, false));
        out.extend(items.into_iter().map(|(id, n, sel)| row(id, n, 1, sel)));
    };
    let last = l.drafts.len().saturating_sub(1);
    let new = l.drafts.iter().enumerate().filter(|(i, d)| {
        let known = d.id.is_some_and(|id| p.parts.contains_key(&id));
        !known && (d.dirty() || (*i == last && !d.builtin))
    });
    group(
        "Not saved",
        new.map(|(i, d)| (format!("draft:{i}"), d.part.name.clone(), i == last))
            .collect(),
    );
    let project = p.parts.iter().map(|(id, x)| {
        let d = l.drafts.iter().find(|d| d.id == Some(*id));
        let name = match d {
            Some(d) if d.dirty() => format!("{} (not saved)", d.part.name),
            _ => x.name.clone(),
        };
        let selected = open.is_some_and(|d| d.id == Some(*id));
        (format!("part:{}", String::from(*id)), name, selected)
    });
    group("Project parts", project.collect());
    let builtin = l.builtin.iter().map(|x| {
        let selected = open.is_some_and(|d| d.builtin && d.part == *x);
        (format!("builtin:{}", x.name), x.name.clone(), selected)
    });
    group("Built-in parts", builtin.collect());
    out
}
fn browse(l: &mut Library, p: &Project, id: &str) {
    match id.split_once(':') {
        Some(("draft", i)) => {
            let i = i.parse::<usize>().ok().filter(|i| *i < l.drafts.len());
            if let Some(i) = i {
                let d = l.drafts.remove(i);
                l.pick(d);
            }
        }
        Some(("part", hex)) => {
            if let Ok(id) = PartId::try_from(hex.to_string()) {
                l.pick_id(p, id);
            }
        }
        Some(("builtin", name)) => {
            let d = l
                .builtin
                .iter()
                .find(|x| x.name == name)
                .map(Draft::builtin);
            if let Some(d) = d {
                l.pick(d);
            }
        }
        _ => {}
    }
}

/// The part placed once at the origin, so the views look exactly like the schematic and the board.
fn scene(part: &Part) -> Project {
    let mut fields = part.fields.clone();
    fields.retain(|k, _| k == "value");
    let symbol = Symbol {
        part: PartId(0),
        designator: format!("{}?", part.prefix),
        at: Pt::default(),
        rot: Angle(0),
        mirror: false,
        fields,
        spice_override: None,
    };
    let placed = part.footprint.clone().map(|footprint| Placed {
        symbol: None,
        designator: String::new(),
        footprint,
        at: Pt::default(),
        rot: Angle(0),
        back: false,
        locked: true,
        nets: BTreeMap::new(),
    });
    let sheet = Sheet {
        symbols: BTreeMap::from([(SymbolId(0), symbol)]),
        ..Default::default()
    };
    Project {
        sheets: BTreeMap::from([(SheetId(0), sheet)]),
        parts: BTreeMap::from([(PartId(0), part.clone())]),
        board: Some(Board {
            footprints: placed.map(|f| (FootprintId(0), f)).into_iter().collect(),
            ..Default::default()
        }),
        ..Default::default()
    }
}
/// Selects and drags in one view; a finished drag is one undo step.
fn input(
    ui: &egui::Ui,
    resp: &egui::Response,
    l: &mut Library,
    p: &Project,
    view: View,
    pads: bool,
) {
    // Pressing here commits a text field before the selection changes.
    if resp.is_pointer_button_down_on()
        && let Some(id) = ui.memory(|m| m.focused())
    {
        ui.memory_mut(|m| m.surrender_focus(id));
    }
    let world = |q: Pos2| view.to_world(resp.rect, q);
    let tol = 7.0 / view.scale;
    let part = l.part();
    let hit = |at| {
        if pads {
            draft::hit_pad(&part, at, tol)
        } else {
            draft::hit_symbol(&part, at, tol)
        }
    };
    let origin = ui.input(|i| i.pointer.press_origin()).map(world);
    let now = resp.interact_pointer_pos().map(world);
    if !pads && l.tool != Tool::Select {
        // The press position is gone in the frame that ends the drag.
        if resp.drag_started_by(PointerButton::Primary) {
            l.corner = origin;
        }
        let ends = l.corner.zip(now).filter(|_| {
            resp.dragged_by(PointerButton::Primary) || resp.drag_stopped_by(PointerButton::Primary)
        });
        let Some((a, b)) = ends else { return };
        let (a, b) = (draft::snap(a, draft::FINE), draft::snap(b, draft::FINE));
        if resp.drag_stopped() {
            let mut part = part;
            if let Some(sel) = draft::add_shape(&mut part, a, b, l.tool == Tool::Rect) {
                l.edit(p, part);
                l.sel = Some(sel);
            }
            return;
        }
        let (a, b) = (view.to_screen(resp.rect, a), view.to_screen(resp.rect, b));
        let stroke = Stroke::new(1.5, EdaTokens::get(ui.ctx()).selection);
        let painter = ui.painter_at(resp.rect);
        if l.tool == Tool::Rect {
            painter.rect_stroke(Rect::from_two_pos(a, b), 0.0, stroke, StrokeKind::Middle);
        } else {
            painter.line_segment([a, b], stroke);
        }
        return;
    }
    if resp.clicked()
        && let Some(at) = now
    {
        l.sel = hit(at);
    }
    if resp.drag_started_by(PointerButton::Primary) {
        l.drag = origin.and_then(|at| Some((hit(at)?, at)));
        if let Some((sel, _)) = l.drag {
            l.sel = Some(sel);
        }
    }
    if resp.drag_stopped_by(PointerButton::Primary)
        && let Some((sel, from)) = l.drag.take()
        && let Some(to) = now
    {
        let mut part = part;
        draft::shift(&mut part, sel, to - from);
        l.edit(p, part);
    }
}
fn labels(ui: &egui::Ui, rect: Rect, view: View, part: &Part, sel: Option<Sel>, pads: bool) {
    let (t, eda) = (Tokens::get(ui.ctx()), EdaTokens::get(ui.ctx()));
    let painter = ui.painter_at(rect);
    let at = |q: Pt| view.to_screen(rect, q);
    // The schematic canvas labels its pins itself.
    for p in part.footprint.iter().filter(|_| pads).flat_map(|f| &f.pads) {
        // The number of a drilled pad stands on the hole, which has the canvas color.
        let color = if p.drill.is_some() {
            t.text
        } else {
            t.on_accent
        };
        let font = FontId::proportional(Tokens::BODY);
        painter.text(at(p.at), Align2::CENTER_CENTER, &p.number, font, color);
    }
    let Some(sel) = sel.filter(|x| matches!(x, Sel::Pad(_)) == pads) else {
        return;
    };
    let points: Vec<Pos2> = draft::outline(part, sel).into_iter().map(at).collect();
    if !points.is_empty() {
        let around = Rect::from_points(&points).expand(6.0);
        let stroke = Stroke::new(1.5, eda.selection);
        painter.rect_stroke(around, 2.0, stroke, StrokeKind::Outside);
    }
}
fn canvas(ui: &mut egui::Ui, rect: Rect, l: &mut Library, p: &Project, pads: bool) {
    let mut part = l.part();
    let id = ui.scope_id().with(("part_view", pads));
    let old = if pads {
        l.footprint.view
    } else {
        l.symbol.view
    };
    // The pointer position of this frame shows the drag before it becomes an edit.
    if let Some((sel, from)) = l.drag.filter(|d| matches!(d.0, Sel::Pad(_)) == pads)
        && let Some(q) = ui.input(|i| i.pointer.interact_pos())
    {
        draft::shift(&mut part, sel, old.to_world(rect, q) - from);
    }
    let drawn = scene(&part);
    ui.scope_builder(UiBuilder::new().max_rect(rect).id_salt(id), |ui| {
        if pads {
            let none = part.footprint.as_ref().is_none_or(|f| f.pads.is_empty());
            if none && !l.footprint.fitted {
                l.footprint
                    .view
                    .fit(rect, Pt::mm(-5.0, -5.0), Pt::mm(5.0, 5.0));
                l.footprint.fitted = true;
            }
            board::show(ui, &drawn, &mut l.footprint);
        } else {
            let none = part.pins.len() + part.drawings.len() < 2;
            if none && !l.symbol.fitted {
                let far = Pt::new(8 * draft::GRID, 8 * draft::GRID);
                l.symbol.view.fit(rect, Pt::default() - far, far);
                l.symbol.fitted = true;
            }
            schematic::show(ui, &drawn, SheetId(0), &mut l.symbol);
        }
    });
    let view = if pads {
        l.footprint.view
    } else {
        l.symbol.view
    };
    labels(ui, rect, view, &part, l.sel, pads);
    // On top of the canvas, which therefore only draws.
    let resp = ui.interact(rect, id.with("input"), Sense::click_and_drag());
    let name = if pads { "Footprint" } else { "Symbol" };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, name));
    input(ui, &resp, l, p, view, pads);
    let mut next = view;
    next.navigate(ui, &resp);
    if next != view {
        if pads {
            l.footprint.view = next;
        } else {
            l.symbol.view = next;
        }
        ui.ctx().request_repaint();
    }
    let t = Tokens::get(ui.ctx());
    ui.painter_at(rect).text(
        rect.left_bottom() + egui::vec2(12.0, -12.0),
        Align2::LEFT_BOTTOM,
        name,
        FontId::proportional(Tokens::HEADING),
        t.text_dim,
    );
}
fn keys(ui: &egui::Ui, s: &mut AppState) {
    if ui.ctx().text_edit_focused() {
        return;
    }
    let hit = |k| ui.input(|i| i.key_pressed(k) && !i.modifiers.any());
    if hit(Key::Escape) {
        s.library.tool = Tool::Select;
        s.library.sel = None;
    }
    if hit(Key::Delete) || hit(Key::Backspace) {
        apply(s, "part.delete");
    }
    if hit(Key::F) {
        s.library.symbol.fitted = false;
        s.library.footprint.fitted = false;
    }
}

pub fn show(ui: &mut egui::Ui, s: &mut AppState) {
    let p = s.session.project().clone();
    s.library.sync(&p);
    keys(ui, s);
    let full = ui.available_rect_before_wrap();
    let (left, rest) = full.split_left_right_at_x(full.left() + 230.0);
    let (middle, right) = rest.split_left_right_at_x((rest.right() - 290.0).max(rest.left()));
    // The form goes first: a field that loses focus is committed before a click changes the selection.
    ui.scope_builder(UiBuilder::new().max_rect(right.shrink(6.0)), |ui| {
        form(ui, s, &p);
    });
    let p = s.session.project().clone();
    let (symbol, footprint) = middle.split_left_right_at_fraction(0.5);
    canvas(ui, symbol, &mut s.library, &p, false);
    canvas(ui, footprint, &mut s.library, &p, true);
    let t = Tokens::get(ui.ctx());
    ui.painter()
        .vline(symbol.right(), symbol.y_range(), Stroke::new(1.0, t.border));
    let problems = s.library.problems(&p);
    if let Some(first) = problems.iter().max_by_key(|f| f.severity) {
        let color = match first.severity {
            Severity::Error => t.error,
            _ => t.warning,
        };
        let more = match problems.len() {
            1 => String::new(),
            n => format!(" (+{})", n - 1),
        };
        let pill = format!("{}{more}", first.message);
        if cc_ui::shell::status_pills(ui, middle, &[(pill, color)]).is_some() {
            s.notice = Some(list(&problems));
        }
    }
    let picked = ui
        .scope_builder(UiBuilder::new().max_rect(left.shrink(6.0)), |ui| {
            text_row(ui, "Search", &mut s.library.query);
            tree::browser(ui, "Parts", &rows(&s.library, &p))
        })
        .inner;
    if let Some(tree::Event::Select(id)) = picked {
        browse(&mut s.library, &p, &id);
    }
    if let Some(id) = s.library.queued.take() {
        apply(s, &id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, pos2, vec2};
    fn frame(ctx: &egui::Context, s: &mut AppState, events: Vec<Event>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 700.0))),
            events,
            focused: true,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| show(ui, s)).textures_delta.clear();
    }
    fn button(pos: Pos2, pressed: bool) -> Vec<Event> {
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]
    }
    fn click(ctx: &egui::Context, s: &mut AppState, pos: Pos2) {
        frame(ctx, s, button(pos, true));
        frame(ctx, s, button(pos, false));
    }
    fn drag(ctx: &egui::Context, s: &mut AppState, a: Pos2, b: Pos2) {
        frame(ctx, s, button(a, true));
        for q in [a.lerp(b, 0.5), b] {
            frame(ctx, s, vec![Event::PointerMoved(q)]);
        }
        frame(ctx, s, button(b, false));
        frame(ctx, s, vec![]);
    }
    /// The divider project with its resistor open.
    fn start() -> (egui::Context, AppState) {
        let ctx = egui::Context::default();
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        frame(&ctx, &mut s, vec![]);
        let p = s.session.project().clone();
        s.library.pick_id(&p, samples::part_id("R"));
        frame(&ctx, &mut s, vec![]);
        frame(&ctx, &mut s, vec![]);
        (ctx, s)
    }
    const SYMBOL: Rect = Rect {
        min: pos2(230.0, 0.0),
        max: pos2(570.0, 700.0),
    };
    const FOOTPRINT: Rect = Rect {
        min: pos2(570.0, 0.0),
        max: pos2(910.0, 700.0),
    };
    #[test]
    fn dragging_a_pin_and_a_pad_is_one_undo_step_each() {
        let (ctx, mut s) = start();
        let old = s.library.part();
        let v = s.library.symbol.view;
        let to = old.pins[0].at + Pt::new(2 * draft::GRID, 0);
        let (a, b) = (v.to_screen(SYMBOL, old.pins[0].at), v.to_screen(SYMBOL, to));
        drag(&ctx, &mut s, a, b + vec2(2.0, 2.0));
        assert_eq!(s.library.part().pins[0].at, to);
        assert_eq!(s.library.sel, Some(Sel::Pin(0)));
        let v = s.library.footprint.view;
        let pad = |s: &AppState| s.library.part().footprint.unwrap().pads[1].at;
        let a = v.to_screen(FOOTPRINT, pad(&s));
        let b = v.to_screen(FOOTPRINT, Pt::mm(1.0, 0.5));
        drag(&ctx, &mut s, a, b);
        assert_eq!(pad(&s), Pt::mm(1.0, 0.5));
        assert_eq!(s.library.drafts.last().unwrap().undo.len(), 2);
        apply(&mut s, "edit.undo");
        apply(&mut s, "edit.undo");
        assert_eq!(s.library.part(), old);
    }
    #[test]
    fn rectangle_tool_draws_on_the_fine_grid() {
        let (ctx, mut s) = start();
        let old = s.library.part().drawings.len();
        assert!(super::super::action(&mut s, "tool.rect"));
        frame(&ctx, &mut s, vec![]);
        let v = s.library.symbol.view;
        let (a, b) = (
            Pt::new(draft::GRID, 0),
            Pt::new(2 * draft::GRID, draft::FINE * 5),
        );
        drag(&ctx, &mut s, v.to_screen(SYMBOL, a), v.to_screen(SYMBOL, b));
        let part = s.library.part();
        assert_eq!(part.drawings.len(), old + 1);
        assert_eq!(draft::outline(&part, Sel::Shape(old))[2], b);
    }
    #[test]
    fn typed_text_goes_to_its_own_item() {
        let (ctx, mut s) = start();
        let v = s.library.symbol.view;
        let pins = s.library.part().pins;
        let at = |i: usize| v.to_screen(SYMBOL, pins[i].at);
        click(&ctx, &mut s, at(0));
        assert_eq!(s.library.sel, Some(Sel::Pin(0)));
        frame(&ctx, &mut s, vec![]);
        // The Number field is the first row under the header.
        let field = pos2(1100.0, 6.0 + Tokens::HEADER + 12.0 + Tokens::CONTROL / 2.0);
        click(&ctx, &mut s, field);
        assert!(ctx.text_edit_focused());
        frame(&ctx, &mut s, vec![Event::Text("7".into())]);
        click(&ctx, &mut s, at(1));
        frame(&ctx, &mut s, vec![]);
        let now = s.library.part().pins;
        assert_eq!(s.library.sel, Some(Sel::Pin(1)));
        assert!(now[0].number.contains('7'), "{now:?}");
        assert_eq!(now[1], pins[1]);
        // A ribbon click arrives before the form is drawn, but runs after the commit.
        click(&ctx, &mut s, field);
        frame(&ctx, &mut s, vec![Event::Text("8".into())]);
        let ribbon = pos2(5.0, 695.0);
        frame(&ctx, &mut s, button(ribbon, true));
        super::super::action(&mut s, "part.pin");
        frame(&ctx, &mut s, button(ribbon, false));
        let now = s.library.part().pins;
        assert_eq!(now.len(), 3);
        assert!(now[1].number.contains('8'), "{now:?}");
    }
    #[test]
    fn list_is_filtered_and_every_state_draws() {
        let (ctx, mut s) = start();
        let p = s.session.project().clone();
        s.library.query = "2n".into();
        let names: Vec<_> = rows(&s.library, &p).into_iter().map(|r| r.label).collect();
        assert_eq!(names, ["Built-in parts", "2N3904", "2N3906"]);
        browse(&mut s.library, &p, "builtin:2N3904");
        assert_eq!(s.library.part().name, "2N3904");
        for id in [
            "part.pad",
            "part.pin",
            "tool.line",
            "part.new",
            "part.pad",
            "part.import",
        ] {
            apply(&mut s, id);
            frame(&ctx, &mut s, vec![]);
        }
        s.library.query.clear();
        let rows = rows(&s.library, &p);
        assert_eq!(rows[0].label, "Not saved");
        assert_eq!(rows[1].label, "2N3904 copy");
        assert!(rows[2].selected);
    }
}
