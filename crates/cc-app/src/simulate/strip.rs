//! The schematic above the plots: click to probe, and playback of a run.
use super::{Sim, data, flow};
use cc_canvas::plot::si;
use cc_look::{EdaTokens, Tokens};
use cc_model::{Project, Pt, SheetId};
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use std::sync::Arc;

/// Distance between two current marks.
const SPACING: f32 = 26.0;
/// Seconds one pass over the visible range takes.
const PASS: f64 = 12.0;
const REACH: f32 = 8.0;

#[derive(Default)]
pub struct Strip {
    view: cc_canvas::schematic::State,
    flow: Option<(Arc<Project>, SheetId, flow::Flow)>,
    /// The project, and the same with a sheet for every channel.
    flat: Option<(Arc<Project>, Arc<Project>)>,
    /// The size and the view of the last automatic fit.
    fitted: Option<(Vec2, cc_canvas::View)>,
    pub playing: bool,
    /// Playback position on the x axis; `None` before playback is used.
    pub at: Option<f64>,
    /// How far the marks of each piece have moved, in points.
    moved: Vec<f32>,
    pub sheet: usize,
    #[cfg(test)]
    rect: Option<Rect>,
}
impl Strip {
    /// What is simulated: every channel has a page of its own here.
    pub fn flat(&mut self, p: &Arc<Project>) -> Arc<Project> {
        if let Some((_, flat)) = self.flat.as_ref().filter(|x| Arc::ptr_eq(&x.0, p)) {
            return flat.clone();
        }
        let flat = match p.expanded() {
            std::borrow::Cow::Borrowed(_) => p.clone(),
            std::borrow::Cow::Owned(x) => Arc::new(x),
        };
        self.flat = Some((p.clone(), flat.clone()));
        flat
    }
}
#[cfg(test)]
impl Strip {
    pub fn place(&self) -> (cc_canvas::View, Rect) {
        (self.view.view, self.rect.unwrap())
    }
}
/// What a click asked for.
pub enum Probe {
    /// A result name, to show or hide.
    Toggle(String),
}

fn segment_distance(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let d = b - a;
    let t = ((p - a).dot(d) / d.length_sq().max(1e-6)).clamp(0.0, 1.0);
    p.distance(a + d * t)
}

/// `live`: the results belong to the schematic as it is now, so they may be drawn on it.
pub fn show(ui: &mut Ui, p: &Arc<Project>, sim: &mut Sim, live: bool) -> Option<Probe> {
    let (t, eda) = (Tokens::get(ui.ctx()), EdaTokens::get(ui.ctx()));
    let p = &sim.strip.flat(p);
    let sheets: Vec<SheetId> = p.sheets.keys().copied().collect();
    let s = &mut sim.strip;
    s.sheet = s.sheet.min(sheets.len().saturating_sub(1));
    let id = *sheets.get(s.sheet)?;
    if !matches!(&s.flow, Some((q, sheet, _)) if Arc::ptr_eq(p, q) && *sheet == id) {
        s.view.fitted &= matches!(&s.flow, Some((_, sheet, _)) if *sheet == id);
        s.flow = Some((p.clone(), id, flow::flow(p, id)));
        s.moved.clear();
    }
    let rect = ui.available_rect_before_wrap();
    #[cfg(test)]
    {
        s.rect = Some(rect);
    }
    // A placing tool without a part only shows the sheet: nothing can be selected or dragged here.
    s.view.tool = "place".into();
    s.view.grid_off = true;
    // The sheet follows the size of the strip until the user moves it.
    if s.fitted
        .is_some_and(|f| f.0 != rect.size() && f.1 == s.view.view)
    {
        s.view.fitted = false;
    }
    let fits = !s.view.fitted;
    cc_canvas::schematic::show(ui, p, id, &mut s.view);
    if fits && s.view.fitted {
        // Room for the labels around the symbols, which the fit does not know.
        s.view.view.scale *= 0.82;
        s.fitted = Some((rect.size(), s.view.view));
        ui.ctx().request_repaint();
    }
    // It takes all input, so the sheet below shows no hints of its tools.
    let id = ui.scope_id().with("probe");
    let hit = ui.interact(rect, id, Sense::click_and_drag());
    cc_canvas::schematic::navigate(&mut s.view.view, ui, &hit);
    if hit.double_clicked() {
        s.view.fitted = false;
    }
    if hit.dragged_by(egui::PointerButton::Primary) {
        let v = &mut s.view.view;
        v.center.0 -= f64::from(hit.drag_delta().x) / v.scale;
        v.center.1 -= f64::from(hit.drag_delta().y) / v.scale;
    }
    let painter = ui.painter_at(rect);
    let view = s.view.view;
    let at = |q: Pt| view.to_screen(rect, q);
    let (_, _, flow) = s.flow.as_ref()?;

    let shown = |name: &str| sim.panes.iter().any(|q| q.names.iter().any(|n| n == name));
    let run = sim.data.as_ref().filter(|_| live);
    let here = s.at.or(run.filter(|d| d.x.len() < 2).map(|_| 0.0));
    if let (Some(d), Some(here)) = (run, here) {
        // One color scale for the whole run, so a color means the same voltage all the time.
        let top = sim.strongest.0;
        s.moved.resize(flow.pieces.len(), 0.0);
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        for (piece, moved) in flow.pieces.iter().zip(&mut s.moved) {
            let v = if piece.net == "v(0)" {
                Some(0.0)
            } else {
                data::value(d, &piece.net, here)
            };
            let (a, b) = (at(piece.a), at(piece.b));
            if let Some(v) = v {
                painter.line_segment([a, b], Stroke::new(2.0, voltage_color(v / top, &t)));
            }
            let Some(terms) = &piece.current else {
                continue;
            };
            let sum = terms
                .iter()
                .filter_map(|(n, k)| data::value(d, n, here).map(|v| v * k));
            let amps: f64 = sum.sum();
            let part = (amps / sim.strongest.1).abs();
            if part.is_nan() || part < 1e-3 {
                continue;
            }
            // Slow for small currents, but still visibly moving.
            let speed = (12.0 + 60.0 * part.sqrt()) as f32 * amps.signum() as f32;
            if s.playing {
                *moved = (*moved + speed * dt).rem_euclid(SPACING);
            }
            marks(&painter, a, b, *moved, amps < 0.0, t.text);
        }
    } else {
        for piece in flow.pieces.iter().filter(|q| shown(&q.net)) {
            let stroke = Stroke::new(2.0, sim.colors.get(&piece.net, &eda));
            painter.line_segment([at(piece.a), at(piece.b)], stroke);
        }
    }
    let ring = |c: Pos2, name: &str| {
        painter.circle(
            c,
            5.0,
            t.canvas,
            Stroke::new(2.0, sim.colors.get(name, &eda)),
        );
        painter.circle_filled(c, 2.0, sim.colors.get(name, &eda));
    };
    for pin in flow.pins.iter().filter(|q| shown(&q.current)) {
        ring(at(pin.at), &pin.current);
    }
    // The longest piece of each probed net carries its marker.
    let mut nets: Vec<&flow::Piece> = Vec::new();
    for piece in flow.pieces.iter().filter(|q| shown(&q.net)) {
        let long = |q: &flow::Piece| at(q.a).distance(at(q.b));
        match nets.iter_mut().find(|q| q.net == piece.net) {
            Some(q) if long(q) < long(piece) => *q = piece,
            Some(_) => {}
            None => nets.push(piece),
        }
    }
    for q in nets {
        ring(at(q.a) + (at(q.b) - at(q.a)) / 2.0, &q.net);
    }

    let pointer = hit.hover_pos()?;
    let pin = flow
        .pins
        .iter()
        .map(|q| (at(q.at).distance(pointer), q.at, &q.current))
        .filter(|q| q.0 <= REACH)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let wire = flow
        .pieces
        .iter()
        .filter(|q| q.net != "v(0)")
        .map(|q| (segment_distance(pointer, at(q.a), at(q.b)), &q.net))
        .filter(|q| q.0 <= REACH)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let name = match (pin, wire) {
        (Some((_, c, name)), _) => {
            painter.circle_stroke(at(c), 7.0, Stroke::new(1.0, t.accent));
            name.clone()
        }
        (None, Some((_, net))) => {
            for q in flow.pieces.iter().filter(|q| q.net == *net) {
                let stroke = Stroke::new(4.0, t.accent.gamma_multiply(0.35));
                painter.line_segment([at(q.a), at(q.b)], stroke);
            }
            net.clone()
        }
        _ => return None,
    };
    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    let what = if name.starts_with('i') {
        "Current into the pin"
    } else {
        "Voltage of the net"
    };
    let value = run
        .zip(here)
        .and_then(|(d, x)| data::value(d, &name, x))
        .map(|v| {
            let unit = if name.starts_with('i') { "A" } else { "V" };
            format!(" = {}", si(v, unit))
        });
    let act = if shown(&name) { "remove it" } else { "plot it" };
    let tip = format!(
        "{name}{}\n{what}. Click to {act}.",
        value.unwrap_or_default()
    );
    let clicked = hit.clicked();
    hit.on_hover_text_at_pointer(tip);
    clicked.then_some(Probe::Toggle(name))
}

/// Green above ground, red below it, gray at zero.
fn voltage_color(part: f64, t: &Tokens) -> Color32 {
    let end = if part < 0.0 { t.error } else { t.success };
    // The square root keeps small voltages apart from ground.
    let k = part.abs().min(1.0).sqrt() as f32;
    t.text_dim.lerp_to_gamma(end, k)
}

/// Small arrow heads along a piece of wire that point where the current flows.
fn marks(painter: &egui::Painter, a: Pos2, b: Pos2, moved: f32, back: bool, color: Color32) {
    let (d, long) = (b - a, a.distance(b));
    if long < 8.0 {
        return;
    }
    let dir = d / long;
    let head = if back { -dir } else { dir };
    // Corners and junctions stay free; a short piece gets one mark in its middle.
    let short = long < SPACING;
    let mut x = if short { long / 2.0 } else { moved };
    while x < long {
        if short || (x > 7.0 && x < long - 7.0) {
            let c = a + dir * x;
            let side = Vec2::new(-head.y, head.x) * 3.0;
            let v = vec![c + head * 4.0, c - head * 2.5 + side, c - head * 2.5 - side];
            painter.add(Shape::convex_polygon(v, color, Stroke::NONE));
        }
        x += SPACING;
    }
}

/// Play button, slider and position. `range` is the visible part of the x axis.
pub fn player(ui: &mut Ui, sim: &mut Sim, range: (f64, f64), unit: &str) {
    let t = Tokens::get(ui.ctx());
    let s = &mut sim.strip;
    let (a, b) = range;
    let now = s.at.unwrap_or(a).clamp(a, b);
    if s.playing {
        let dt = f64::from(ui.input(|i| i.stable_dt).min(0.1));
        let next = now + (b - a) * dt / PASS;
        s.at = Some(if next > b { a } else { next });
        ui.ctx().request_repaint();
    }
    let (icon, tip) = if s.playing {
        ("stop", "Pause playback (Space)")
    } else {
        ("run", "Play the run on the schematic (Space)")
    };
    if super::icon_button(ui, icon, tip, s.playing) {
        s.playing = !s.playing;
        s.at = Some(now);
    }
    let end = 190.0;
    let mut part = (now - a) / (b - a);
    ui.spacing_mut().slider_width = (ui.available_width() - end).max(60.0);
    let slider = egui::Slider::new(&mut part, 0.0..=1.0)
        .show_value(false)
        .handle_shape(egui::style::HandleShape::Circle);
    let r = ui
        .scope(|ui| {
            let v = &mut ui.visuals_mut();
            v.widgets.inactive.bg_fill = t.control_border.gamma_multiply(0.6);
            v.selection.bg_fill = t.accent;
            // The handle follows the row height.
            ui.spacing_mut().interact_size.y = 14.0;
            ui.spacing_mut().slider_rail_height = 3.0;
            ui.add(slider)
        })
        .inner;
    r.widget_info(|| egui::WidgetInfo::slider(true, part, "Playback position"));
    if r.changed() {
        s.at = Some(a + part * (b - a));
        s.playing = false;
    }
    let ink = if s.at.is_some() { t.text } else { t.text_dim };
    let text = si(s.at.unwrap_or(a), unit);
    ui.add_sized(
        vec2(74.0, 20.0),
        egui::Label::new(egui::RichText::new(text).monospace().color(ink)),
    );
    // What the wire colors mean.
    let top = sim.strongest.0;
    let (bar, _) = ui.allocate_exact_size(vec2(90.0, 20.0), Sense::hover());
    let n = 24;
    for i in 0..n {
        let x = |i: i32| bar.left() + bar.width() * i as f32 / n as f32;
        let part = f64::from(i * 2 - n + 1) / f64::from(n);
        let r = Rect::from_min_max(pos2(x(i), bar.top()), pos2(x(i + 1), bar.top() + 4.0));
        ui.painter().rect_filled(r, 0.0, voltage_color(part, &t));
    }
    for (x, v, align) in [
        (bar.left(), -top, egui::Align2::LEFT_BOTTOM),
        (bar.right(), top, egui::Align2::RIGHT_BOTTOM),
    ] {
        let font = egui::FontId::proportional(10.0);
        let at = pos2(x, bar.bottom() + 1.0);
        ui.painter().text(at, align, si(v, "V"), font, t.text_dim);
    }
}

/// The largest voltage and the largest current of a run, never zero.
pub fn strongest(d: &cc_spice::RunData) -> (f64, f64) {
    let top = |current: bool| {
        let y = d.vectors.iter().filter(|v| v.0.starts_with('i') == current);
        let y = y.flat_map(|v| v.1).filter(|v| v.is_finite());
        y.fold(0.0_f64, |a, v| a.max(v.abs())).max(1e-15)
    };
    (top(false), top(true))
}
