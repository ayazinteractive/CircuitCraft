//! The symbol and the footprint view: selecting, dragging and drawing.
use super::draft::{self, Form, Sel};
use super::{Library, Panel, Tool};
use crate::parts_panel::scene;
use cc_canvas::{View, board, schematic};
use cc_look::{EdaTokens, Tokens};
use cc_model::*;
use egui::{Align2, FontId, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, UiBuilder, vec2};

/// The drawing the active tool makes from its points so far.
fn drawing(l: &Library, pads: bool, now: Pt) -> Vec<DrawingKind> {
    let Some((_, a, end)) = l.corner.filter(|c| c.0 == pads) else {
        return Vec::new();
    };
    let grid = if pads { draft::ART_GRID } else { draft::FINE };
    let now = draft::snap(now, grid);
    match (l.tool, end) {
        (Tool::Line, _) | (Tool::Arc, None) => draft::forms(Form::Line, a, now, pads),
        (Tool::Rect, _) => draft::forms(Form::Rect, a, now, pads),
        (Tool::Circle, _) => draft::forms(Form::Circle, a, now, pads),
        (Tool::Arc, Some(b)) => draft::forms(Form::Arc(now), a, b, pads),
        _ => Vec::new(),
    }
}
fn layer(l: &Library, pads: bool) -> Option<LayerId> {
    pads.then(|| l.layer.unwrap_or(F_SILK))
}
/// Press, drag and release draw a line, a rectangle or a circle; an arc needs a click for its third point.
fn draw(
    resp: &egui::Response,
    l: &mut Library,
    p: &Project,
    at: Option<Pt>,
    from: Option<Pt>,
    pads: bool,
) {
    let grid = if pads { draft::ART_GRID } else { draft::FINE };
    if l.tool == Tool::Text {
        let Some(at) = at.filter(|_| resp.clicked()) else {
            return;
        };
        let text = DrawingKind::Text {
            at: draft::snap(at, grid),
            text: "Text".into(),
            height: if pads { Nm::mm(1.0) } else { Nm(draft::GRID) },
            rot: Angle(0),
        };
        let mut part = l.part();
        l.sel = draft::add_drawings(&mut part, vec![text], layer(l, pads));
        l.edit(p, part);
        l.tool = Tool::Select;
        return;
    }
    let third = matches!(l.corner, Some((side, _, Some(_))) if side == pads);
    if resp.drag_started_by(PointerButton::Primary) && !third {
        l.corner = from.map(|a| (pads, draft::snap(a, grid), None));
    }
    let done = resp.drag_stopped_by(PointerButton::Primary) || (third && resp.clicked());
    let Some(at) = at.filter(|_| done) else {
        return;
    };
    if l.tool == Tool::Arc
        && let Some((_, a, end @ None)) = &mut l.corner
    {
        let b = draft::snap(at, grid);
        if b == *a {
            l.corner = None;
        } else {
            *end = Some(b);
        }
        return;
    }
    let mut part = l.part();
    let kinds = drawing(l, pads, at);
    if let Some(sel) = draft::add_drawings(&mut part, kinds, layer(l, pads)) {
        l.edit(p, part);
        l.sel = Some(sel);
    }
    l.corner = None;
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
    // The press position is gone in the frame that ends the drag.
    let origin = ui.input(|i| i.pointer.press_origin()).map(world);
    let now = resp.interact_pointer_pos().map(world);
    if l.tool != Tool::Select {
        draw(resp, l, p, now, origin, pads);
        return;
    }
    if resp.clicked() || resp.drag_started_by(PointerButton::Primary) {
        let part = l.part();
        let hit = |at| {
            if pads {
                draft::hit_footprint(&part, at, tol)
            } else {
                draft::hit_symbol(&part, l.unit, at, tol)
            }
        };
        if resp.clicked()
            && let Some(at) = now
        {
            l.sel = hit(at);
            l.panel = Panel::Properties;
        }
        if resp.drag_started_by(PointerButton::Primary) {
            l.drag = origin.and_then(|at| Some((hit(at)?, at)));
            if let Some((sel, _)) = l.drag {
                l.sel = Some(sel);
                l.panel = Panel::Properties;
            }
        }
    }
    if resp.drag_stopped_by(PointerButton::Primary)
        && let Some((sel, from)) = l.drag.take()
        && let Some(to) = now
    {
        let mut part = l.part();
        draft::shift(&mut part, sel, to - from);
        l.edit(p, part);
    }
}
fn outline(ui: &egui::Ui, rect: Rect, view: View, part: &Part, sel: Option<Sel>, pads: bool) {
    let eda = EdaTokens::get(ui.ctx());
    let painter = ui.painter_at(rect);
    let at = |q: Pt| view.to_screen(rect, q);
    let Some(sel) = sel.filter(|x| x.in_footprint() == pads) else {
        return;
    };
    let points: Vec<Pos2> = draft::outline(part, sel).into_iter().map(at).collect();
    if !points.is_empty() {
        let around = Rect::from_points(&points).expand(4.0);
        let stroke = Stroke::new(2.0, eda.selection);
        painter.rect_stroke(around, 2.0, stroke, StrokeKind::Outside);
    }
}
pub fn show(ui: &mut egui::Ui, rect: Rect, l: &mut Library, p: &Project, pads: bool) {
    let mut part = l.part();
    if let Panel::Wizard(w) = &l.panel
        && pads
        && let Ok(f) = w.build()
    {
        part.footprint = Some(f);
    }
    let id = ui.scope_id().with(("part_view", pads));
    let old = if pads {
        l.footprint.view
    } else {
        l.symbol.view
    };
    // The pointer position of this frame shows the drag before it becomes an edit.
    if let Some(q) = ui.input(|i| i.pointer.interact_pos()) {
        let q = old.to_world(rect, q);
        if let Some((sel, from)) = l.drag.filter(|d| d.0.in_footprint() == pads) {
            draft::shift(&mut part, sel, q - from);
        }
        let new = drawing(l, pads, q);
        draft::add_drawings(&mut part, new, layer(l, pads));
    }
    let shown = l.shown(part.clone());
    let drawn = scene(&shown);
    ui.scope_builder(UiBuilder::new().max_rect(rect).id_salt(id), |ui| {
        if pads {
            let none = part.footprint.as_ref().is_none_or(|f| f.pads.is_empty());
            if none && !l.footprint.fitted {
                let (a, b) = (Pt::mm(-5.0, -5.0), Pt::mm(5.0, 5.0));
                l.footprint.view.fit(rect, a, b);
                l.footprint.fitted = true;
            }
            board::show(ui, &drawn, &mut l.footprint);
        } else {
            let none = shown.pins.len() + shown.drawings.len() < 2;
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
    let editing = !matches!(l.panel, Panel::Wizard(_)) || !pads;
    outline(ui, rect, view, &part, l.sel.filter(|_| editing), pads);
    // On top of the canvas, which therefore only draws.
    let resp = ui.interact(rect, id.with("input"), Sense::click_and_drag());
    let name = if pads { "Footprint" } else { "Symbol" };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, name));
    if editing {
        input(ui, &resp, l, p, view, pads);
    }
    let mut next = view;
    cc_canvas::schematic::navigate(&mut next, ui, &resp);
    if next != view {
        if pads {
            l.footprint.view = next;
        } else {
            l.symbol.view = next;
        }
        ui.ctx().request_repaint();
    }
    caption(ui, rect, l, &shown, pads);
    if l.tool != Tool::Select && editing {
        if resp.hovered() {
            ui.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        hint(ui, &resp, l, pads);
    }
}
/// What is shown here, in a corner of the view.
fn caption(ui: &egui::Ui, rect: Rect, l: &Library, part: &Part, pads: bool) {
    let t = if pads {
        // The board is dark in both themes.
        Tokens::dark()
    } else {
        Tokens::get(ui.ctx())
    };
    let named = part.footprint.as_ref().map(|f| f.name.as_str());
    let text = match named.filter(|_| pads) {
        Some(n) if !n.is_empty() => format!("Footprint  {n}"),
        _ if pads => "Footprint".into(),
        _ => match l
            .drafts
            .last()
            .map(|d| &d.part)
            .filter(|x| !x.units.is_empty())
        {
            None => "Symbol".into(),
            Some(_) if l.unit == 0 => "Symbol  what all units share".into(),
            Some(x) => format!("Symbol  unit {}", x.unit_title(l.unit)),
        },
    };
    let painter = ui.painter_at(rect);
    let at = rect.left_top() + vec2(Tokens::PAD, Tokens::PAD);
    let font = FontId::proportional(Tokens::SMALL);
    painter.text(at, Align2::LEFT_TOP, text, font, t.text_dim);
    let empty = if pads {
        part.footprint.is_none()
    } else {
        part.pins.is_empty() && part.drawings.is_empty()
    };
    if empty && l.corner.is_none() {
        let text = if pads {
            "No footprint. Add pads, use the wizard or choose an installed one."
        } else {
            "No symbol. Add pins, or let the footprint wizard draw a box with a pin for every pad."
        };
        let font = FontId::proportional(Tokens::BODY);
        let width = (rect.width() - 48.0).max(80.0);
        let galley = painter.layout(text.into(), font, t.text_dim, width);
        let at = Align2::CENTER_CENTER.align_size_within_rect(galley.size(), rect);
        // Below the designator in the middle.
        let at = at.translate(vec2(0.0, if pads { 0.0 } else { 48.0 }));
        painter.galley(at.min, galley, t.text_dim);
    }
}
/// What the active tool needs now, next to the pointer.
fn hint(ui: &egui::Ui, resp: &egui::Response, l: &Library, pads: bool) {
    let Some(at) = resp.hover_pos() else { return };
    let third = matches!(l.corner, Some((side, _, Some(_))) if side == pads);
    let text = match l.tool {
        Tool::Line => "Drag from one end to the other",
        Tool::Rect => "Drag from corner to corner",
        Tool::Circle => "Drag from the center outwards",
        Tool::Arc if third => "Click a point on the arc",
        Tool::Arc => "Drag from one end to the other",
        Tool::Text => "Click where the text goes",
        Tool::Select => return,
    };
    let t = Tokens::get(ui.ctx());
    let font = FontId::proportional(Tokens::SMALL);
    let painter = ui.painter_at(resp.rect);
    let galley = painter.layout_no_wrap(text.into(), font, t.text);
    let size = galley.size() + vec2(12.0, 8.0);
    let mut min = at + vec2(16.0, 16.0);
    min.x = min.x.min(resp.rect.right() - size.x);
    min.y = min.y.min(resp.rect.bottom() - size.y);
    let stroke = Stroke::new(1.0, t.border);
    let back = Rect::from_min_size(min, size);
    painter.rect(back, Tokens::RADIUS, t.panel, stroke, StrokeKind::Inside);
    painter.galley(min + vec2(6.0, 4.0), galley, t.text);
}
