//! Line plots over a shared x axis.
pub mod more;
use cc_look::tokens::{EdaTokens, Tokens};
use egui::{
    Align2, Color32, CursorIcon, FontId, Key, PointerButton, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, pos2, vec2,
};

/// Room for the labels of the y axis; fixed, so stacked plots line up.
const GUTTER: f32 = 64.0;
const RIGHT: f32 = 12.0;
const X_LABELS: f32 = 20.0;
const LEGEND: f32 = 20.0;
/// How far from a cursor line a press still takes hold of it.
const GRAB: f32 = 5.0;
const TEXT: f32 = 11.0;

/// One line. `x` never falls; a value that is not finite is a gap.
#[derive(Clone, Copy, Debug)]
pub struct Trace<'a> {
    pub name: &'a str,
    pub x: &'a [f64],
    pub y: &'a [f64],
    pub unit: &'a str,
    pub color: Color32,
    /// An earlier run, drawn behind the others and without a legend entry.
    pub faded: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct Plot<'a> {
    pub traces: &'a [Trace<'a>],
    pub x_unit: &'a str,
    pub log_x: bool,
    /// Show the labels of the x axis: only on the lowest plot of a stack.
    pub x_labels: bool,
    /// The playback position.
    pub marker: Option<f64>,
    /// Name of the trace drawn with an underlined legend.
    pub selected: Option<&'a str>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    Zoom(f64),
    Cursor(usize),
    Pan,
}
/// What all plots of a stack share.
#[derive(Clone, Debug, Default)]
pub struct Axis {
    /// Visible range; `None` shows everything.
    pub view: Option<(f64, f64)>,
    /// Cursors A and B.
    pub cursors: [Option<f64>; 2],
    /// Where the pointer is, in the plot it is over.
    pub hover: Option<f64>,
    next_hover: Option<f64>,
    grab: Option<Grab>,
    /// Cursor A before the first click of a possible double click.
    before: Option<f64>,
}
impl Axis {
    /// Call once per frame before the plots, so all of them show the same hover position.
    pub fn begin(&mut self) {
        self.hover = self.next_hover.take();
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The legend entry of this trace was clicked.
    Select(usize),
    /// Close button.
    Close,
}

/// The finite range all traces cover, positive on a logarithmic axis.
pub fn extent(traces: &[Trace], log: bool) -> Option<(f64, f64)> {
    let ends = traces.iter().filter_map(|t| {
        let from = if log {
            t.x.partition_point(|x| *x <= 0.0)
        } else {
            0
        };
        Some((*t.x.get(from)?, *t.x.last()?))
    });
    let r = ends.fold((f64::INFINITY, f64::NEG_INFINITY), |a, b| {
        (a.0.min(b.0), a.1.max(b.1))
    });
    (r.0.is_finite() && r.1.is_finite() && r.1 > r.0).then_some(r)
}

/// Position on the axis: the value or its logarithm, and back.
#[derive(Clone, Copy)]
struct Scale {
    log: bool,
    /// Already converted.
    range: (f64, f64),
    from: f32,
    width: f32,
}
impl Scale {
    fn new(log: bool, (a, b): (f64, f64), plot: Rect) -> Self {
        let f = |v: f64| if log { v.log10() } else { v };
        Scale {
            log,
            range: (f(a), f(b)),
            from: plot.left(),
            width: plot.width(),
        }
    }
    fn px(&self, v: f64) -> f32 {
        let v = if self.log { v.log10() } else { v };
        self.px_raw(v)
    }
    fn px_raw(&self, v: f64) -> f32 {
        self.from + ((v - self.range.0) / (self.range.1 - self.range.0)) as f32 * self.width
    }
    fn value(&self, raw: f64) -> f64 {
        if self.log { 10f64.powf(raw) } else { raw }
    }
    fn raw(&self, px: f32) -> f64 {
        let f = f64::from((px - self.from) / self.width);
        self.range.0 + f * (self.range.1 - self.range.0)
    }
    fn at(&self, px: f32) -> f64 {
        self.value(self.raw(px))
    }
    /// The view after moving both ends, kept inside `full`. `None`: everything is visible.
    fn view(&self, (a, b): (f64, f64), full: (f64, f64)) -> Option<(f64, f64)> {
        let f = |v: f64| if self.log { v.log10() } else { v };
        let (lo, hi) = (f(full.0), f(full.1));
        // Closer than this, neighbouring pixels have the same floating-point position.
        let span = (b - a).max((hi - lo) * 1e-9);
        if span >= (hi - lo) * 0.9999 {
            return None;
        }
        let a = a.clamp(lo, hi - span);
        Some((self.value(a), self.value(a + span)))
    }
}

/// Draws one plot into the rest of `ui`. Drag zooms, a click sets cursor A and Shift+click cursor B,
/// the middle button or Shift+drag pans, the wheel zooms at the pointer, a double click fits.
pub fn show(ui: &mut egui::Ui, p: &Plot, axis: &mut Axis) -> Option<Event> {
    let (area, resp) = ui.allocate_exact_size(
        ui.available_size().max(vec2(120.0, 60.0)),
        Sense::click_and_drag(),
    );
    resp.widget_info(|| {
        let names: Vec<_> = p.traces.iter().filter(|t| !t.faded).collect();
        let names: Vec<_> = names.iter().map(|t| t.name).collect();
        let label = format!("Plot of {}", names.join(", "));
        egui::WidgetInfo::labeled(egui::Role::Image, true, label)
    });
    if !ui.is_rect_visible(area) {
        return None;
    }
    let t = Tokens::get(ui.ctx());
    let (font, mono) = (FontId::proportional(TEXT), FontId::monospace(TEXT));
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 0.0, t.canvas);

    let readout = axis.hover.or(axis.cursors[0]);
    let (event, below) = legend(ui, &painter, area, p, readout, &t);
    let plot = Rect::from_min_max(
        pos2(area.left() + GUTTER, below + 4.0),
        area.max - vec2(RIGHT, if p.x_labels { X_LABELS } else { 6.0 }),
    );
    let Some(full) = extent(p.traces, p.log_x) else {
        let text = "No values in this range";
        painter.text(area.center(), Align2::CENTER_CENTER, text, font, t.text_dim);
        return event;
    };
    if plot.width() < 10.0 || plot.height() < 10.0 {
        return event;
    }
    let mut x = Scale::new(p.log_x, axis.view.unwrap_or(full), plot);
    navigate(ui, &resp, plot, &mut x, full, axis);
    if resp.has_focus() {
        painter.rect_stroke(area, 0.0, Stroke::new(1.0, t.accent), StrokeKind::Inside);
    }
    let range = (x.value(x.range.0), x.value(x.range.1));

    // First to data points per column, so one pass gives both the line and the y range.
    let columns = (plot.width() * ui.ctx().pixels_per_point()).ceil() as usize;
    let lines: Vec<Vec<(f64, f64)>> = p
        .traces
        .iter()
        .map(|t| {
            decimate(t.x, t.y, range, columns, &|i| {
                x.at(plot.left() + plot.width() * i)
            })
        })
        .collect();
    let seen = p.traces.iter().zip(&lines).flat_map(|(t, l)| {
        // The points just outside only lead the line to the edge; the values there count.
        let ends = [range.0, range.1].map(|c| sample(t.x, t.y, c).unwrap_or(f64::NAN));
        let inside = l.iter().filter(|p| p.0 >= range.0 && p.0 <= range.1);
        inside.map(|p| p.1).chain(ends)
    });
    let Some((y0, y1)) = spread(seen, 0.06) else {
        let text = "No values in this range";
        painter.text(plot.center(), Align2::CENTER_CENTER, text, font, t.text_dim);
        return event;
    };
    let py = |v: f64| plot.bottom() - ((v - y0) / (y1 - y0)) as f32 * plot.height();

    let grid = Stroke::new(1.0, t.grid_major.gamma_multiply(0.7));
    let minor = Stroke::new(1.0, t.grid.gamma_multiply(0.7));
    let snap = |v: f32| ui.painter().round_to_pixel_center(v);
    let unit = common_unit(p.traces);
    let (values, step) = ticks(y0, y1, (plot.height() / 32.0) as usize);
    for v in &values {
        painter.hline(plot.x_range(), snap(py(*v)), grid);
        let text = tick(*v, step, y0.abs().max(y1.abs()), unit);
        let at = pos2(plot.left() - 6.0, py(*v));
        painter.text(at, Align2::RIGHT_CENTER, text, font.clone(), t.text_dim);
    }
    x_axis(&painter, p, &x, plot, area, (grid, minor), &t);
    painter.rect_stroke(plot, 0.0, Stroke::new(1.0, t.border), StrokeKind::Inside);

    let clip = painter.with_clip_rect(plot);
    for faded in [true, false] {
        for (t, l) in p.traces.iter().zip(&lines).filter(|l| l.0.faded == faded) {
            let width = if faded { 1.0 } else { 1.5 };
            let fade = if faded { 0.45 } else { 1.0 };
            let stroke = Stroke::new(width, t.color.gamma_multiply(fade));
            let mut run: Vec<Pos2> = Vec::new();
            for q in l {
                let at = pos2(x.px(q.0), py(q.1));
                if q.1.is_finite() && at.x.is_finite() {
                    run.push(at);
                } else if run.len() > 1 {
                    clip.add(Shape::line(std::mem::take(&mut run), stroke));
                }
            }
            if run.len() > 1 {
                clip.add(Shape::line(run, stroke));
            }
        }
    }

    if let Some(Grab::Zoom(from)) = axis.grab.filter(|_| resp.dragged())
        && let Some(q) = resp.interact_pointer_pos()
    {
        let to = q.x.clamp(plot.left(), plot.right());
        let r = Rect::from_x_y_ranges(
            egui::Rangef::new(x.px(from), to).as_positive(),
            plot.y_range(),
        );
        clip.rect_filled(r, 0.0, t.accent.gamma_multiply(0.18));
        for x in [r.left(), r.right()] {
            clip.vline(snap(x), plot.y_range(), Stroke::new(1.0, t.accent));
        }
    }
    if let Some(m) = p.marker {
        let dash = Shape::dashed_line(
            &[
                pos2(snap(x.px(m)), plot.top()),
                pos2(snap(x.px(m)), plot.bottom()),
            ],
            Stroke::new(1.0, t.text),
            4.0,
            3.0,
        );
        clip.extend(dash);
    }
    for (c, name) in axis.cursors.iter().zip(["A", "B"]) {
        let Some(c) = c.filter(|c| *c >= range.0 && *c <= range.1) else {
            continue;
        };
        let at = snap(x.px(c));
        clip.vline(at, plot.y_range(), Stroke::new(1.0, t.accent));
        let tag = Rect::from_center_size(pos2(at, plot.top() + 7.0), vec2(14.0, 14.0));
        painter.rect_filled(tag, 2.0, t.accent_fill);
        painter.text(
            tag.center(),
            Align2::CENTER_CENTER,
            name,
            font.clone(),
            t.on_accent,
        );
    }
    if let Some(h) = axis.hover.filter(|h| *h >= range.0 && *h <= range.1) {
        let at = snap(x.px(h));
        clip.vline(at, plot.y_range(), Stroke::new(1.0, t.text_dim));
        for q in p.traces.iter().filter(|q| !q.faded) {
            if let Some(v) = sample(q.x, q.y, h).filter(|v| v.is_finite()) {
                clip.circle(pos2(at, py(v)), 3.0, q.color, Stroke::new(1.0, t.canvas));
            }
        }
        if p.x_labels {
            let galley = painter.layout_no_wrap(si(h, p.x_unit), mono, t.text);
            let half = galley.size().x / 2.0 + 5.0;
            let mid = at.clamp(
                plot.left() + half,
                (plot.right() - half).max(plot.left() + half),
            );
            let r = Rect::from_center_size(
                pos2(mid, plot.bottom() + 11.0),
                vec2(half * 2.0, galley.size().y + 2.0),
            );
            // Hides the axis labels it touches.
            painter.rect_filled(r.expand2(vec2(20.0, 0.0)).intersect(area), 0.0, t.canvas);
            painter.rect(
                r,
                3.0,
                t.panel,
                Stroke::new(1.0, t.border),
                StrokeKind::Inside,
            );
            painter.galley(r.min + vec2(5.0, 1.0), galley, t.text);
        }
    }
    if resp.hovered() && event.is_none() && axis.next_hover != axis.hover {
        // The other plots of the stack drew the old position.
        ui.ctx().request_repaint();
    }
    event
}

fn navigate(
    ui: &egui::Ui,
    resp: &egui::Response,
    plot: Rect,
    x: &mut Scale,
    full: (f64, f64),
    axis: &mut Axis,
) {
    let (shift, middle) = ui.input(|i| {
        (
            i.modifiers.shift,
            i.pointer.button_down(PointerButton::Middle),
        )
    });
    let clamp = |px: f32| px.clamp(plot.left(), plot.right());
    let near = |x: &Scale, axis: &Axis, px: f32| {
        let d = |k: usize| axis.cursors[k].map(|c| (x.px(c) - px).abs());
        (0..2)
            .filter(|k| d(*k).is_some_and(|d| d <= GRAB))
            .min_by(|a, b| d(*a).unwrap_or(GRAB).total_cmp(&d(*b).unwrap_or(GRAB)))
    };
    let hover = resp.hover_pos().filter(|q| plot.expand(2.0).contains(*q));
    if resp.drag_started() {
        let origin = ui.input(|i| i.pointer.press_origin());
        axis.grab = origin.filter(|q| plot.expand(4.0).contains(*q)).map(|q| {
            if middle || shift {
                Grab::Pan
            } else if let Some(k) = near(x, axis, q.x) {
                Grab::Cursor(k)
            } else {
                Grab::Zoom(x.at(clamp(q.x)))
            }
        });
    }
    let mut to = None;
    let r = x.range;
    let per_px = (r.1 - r.0) / f64::from(x.width);
    if let (true, Some(q)) = (resp.dragged(), resp.interact_pointer_pos()) {
        match axis.grab {
            Some(Grab::Cursor(k)) => axis.cursors[k] = Some(x.at(clamp(q.x))),
            Some(Grab::Pan) => {
                let d = f64::from(resp.drag_delta().x) * per_px;
                to = Some((r.0 - d, r.1 - d));
            }
            _ => {}
        }
    }
    if resp.drag_stopped() {
        if let (Some(Grab::Zoom(from)), Some(q)) = (axis.grab, resp.interact_pointer_pos()) {
            let (a, b) = (x.px(from), clamp(q.x));
            if (a - b).abs() >= 4.0 {
                to = Some((x.raw(a.min(b)), x.raw(a.max(b))));
            }
        }
        axis.grab = None;
    }
    if let Some(q) = resp
        .interact_pointer_pos()
        .filter(|q| resp.clicked() && plot.contains(*q))
    {
        if resp.double_clicked() {
            axis.cursors[0] = axis.before;
            axis.view = None;
            *x = Scale::new(x.log, full, plot);
        } else {
            axis.before = axis.cursors[0];
            axis.cursors[usize::from(shift)] = Some(x.at(q.x));
        }
    }
    if let Some(q) = hover {
        let (pinch, wheel) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta()));
        let factor = if pinch != 1.0 {
            f64::from(pinch)
        } else {
            f64::from(wheel.y * 0.004).exp()
        };
        if factor != 1.0 {
            // The value under the pointer stays where it is.
            let at = x.raw(q.x);
            to = Some((at - (at - r.0) / factor, at + (r.1 - at) / factor));
        } else if wheel.x != 0.0 {
            let d = f64::from(wheel.x) * per_px;
            to = Some((r.0 - d, r.1 - d));
        }
        if axis.grab.is_none() || matches!(axis.grab, Some(Grab::Cursor(_))) {
            axis.next_hover = Some(x.at(q.x));
        }
        let icon = match axis.grab {
            Some(Grab::Cursor(_)) => CursorIcon::ResizeHorizontal,
            Some(Grab::Pan) => CursorIcon::Grabbing,
            None if near(x, axis, q.x).is_some() => CursorIcon::ResizeHorizontal,
            _ => CursorIcon::Crosshair,
        };
        ui.ctx().set_cursor_icon(icon);
    }
    if resp.has_focus() {
        let filter = egui::EventFilter {
            horizontal_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, filter));
        let key = |k| ui.input(|i| i.key_pressed(k));
        let (span, mid) = (r.1 - r.0, (r.0 + r.1) / 2.0);
        for (k, d) in [(Key::ArrowLeft, -0.1), (Key::ArrowRight, 0.1)] {
            if key(k) {
                to = Some((r.0 + d * span, r.1 + d * span));
            }
        }
        for (k, f) in [(Key::Plus, 0.4), (Key::Equals, 0.4), (Key::Minus, 0.625)] {
            if key(k) {
                to = Some((mid - span * f, mid + span * f));
            }
        }
        if key(Key::Home) {
            to = Some((f64::NEG_INFINITY, f64::INFINITY));
        }
    }
    if let Some(to) = to {
        axis.view = x.view(to, full);
        *x = Scale::new(x.log, axis.view.unwrap_or(full), plot);
    }
}

/// Names and values above the plot, so they never cover it. Returns the event and the lower edge.
fn legend(
    ui: &egui::Ui,
    painter: &egui::Painter,
    area: Rect,
    p: &Plot,
    readout: Option<f64>,
    t: &Tokens,
) -> (Option<Event>, f32) {
    let mono = FontId::monospace(TEXT);
    let mut event = None;
    let close = Rect::from_min_size(area.right_top() + vec2(-24.0, 0.0), vec2(20.0, LEGEND));
    let id = ui.scope_id().with(("plot legend", area.top().to_bits()));
    let r = ui
        .interact(close, id.with("close"), Sense::click())
        .on_hover_text("Remove this plot");
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Remove this plot"));
    let ink = if r.hovered() || r.has_focus() {
        t.text
    } else {
        t.text_dim
    };
    cc_look::icons::paint(
        ui,
        Rect::from_center_size(close.center(), vec2(11.0, 11.0)),
        "close",
        ink,
    );
    if r.clicked() {
        event = Some(Event::Close);
    }
    let left = area.left() + GUTTER;
    let mut at = pos2(left, area.top() + 2.0);
    for (i, q) in p.traces.iter().enumerate().filter(|q| !q.1.faded) {
        let name = painter.layout_no_wrap(q.name.into(), mono.clone(), t.text);
        let value = readout
            .and_then(|c| sample(q.x, q.y, c))
            .map_or(String::new(), |v| si(v, q.unit));
        let value = painter.layout_no_wrap(value, mono.clone(), t.text_dim);
        // The room for the value is always kept, so names do not jump while the pointer moves.
        let width = 16.0 + name.size().x + 8.0 + value.size().x.max(68.0);
        if at.x + width > close.left() && at.x > left {
            at = pos2(left, at.y + LEGEND);
        }
        let entry = Rect::from_min_size(at, vec2(width, LEGEND - 2.0));
        let r = ui.interact(entry, id.with(q.name), Sense::click());
        r.widget_info(|| {
            let on = p.selected == Some(q.name);
            egui::WidgetInfo::selected(egui::Role::Button, true, on, q.name)
        });
        if r.clicked() {
            event = Some(Event::Select(i));
        }
        let mid = entry.center().y;
        painter.hline(at.x..=at.x + 11.0, mid, Stroke::new(2.0, q.color));
        let y = mid - name.size().y / 2.0;
        let from = at.x + 16.0;
        let end = from + name.size().x;
        painter.galley(pos2(from, y), name, t.text);
        painter.galley(pos2(end + 8.0, y), value, t.text_dim);
        if p.selected == Some(q.name) || r.has_focus() {
            painter.hline(from..=end, entry.bottom(), Stroke::new(1.0, t.accent));
        }
        at.x += width + 12.0;
    }
    (event, at.y + LEGEND)
}

fn x_axis(
    painter: &egui::Painter,
    p: &Plot,
    x: &Scale,
    plot: Rect,
    area: Rect,
    (grid, minor): (Stroke, Stroke),
    t: &Tokens,
) {
    let (a, b) = x.range;
    // Position, text and whether the line is a strong one.
    let marks: Vec<(f64, Option<String>)> = if x.log && b - a >= 0.5 {
        let label = |(v, on): (f64, bool)| (v, on.then(|| si(10f64.powf(v), p.x_unit)));
        log_ticks(a, b).into_iter().map(label).collect()
    } else {
        let (lo, hi) = (x.value(a), x.value(b));
        let (v, step) = ticks(lo, hi, (plot.width() / 90.0) as usize);
        let raw = |v: f64| if x.log { v.log10() } else { v };
        v.into_iter()
            .map(|v| {
                let text = tick(v, step, lo.abs().max(hi.abs()), p.x_unit);
                (raw(v), Some(text))
            })
            .collect()
    };
    let mut free = f32::MIN;
    for (v, text) in marks {
        let at = painter.round_to_pixel_center(x.px_raw(v));
        let stroke = if text.is_some() { grid } else { minor };
        painter.vline(at, plot.y_range(), stroke);
        let Some(text) = text.filter(|_| p.x_labels) else {
            continue;
        };
        let galley = painter.layout_no_wrap(text, FontId::proportional(TEXT), t.text_dim);
        let w = galley.size().x;
        let left = (at - w / 2.0).min(area.right() - w - 2.0);
        if left > free {
            painter.galley(pos2(left, plot.bottom() + 4.0), galley, t.text_dim);
            free = left + w + 10.0;
        }
    }
}

fn common_unit<'a>(traces: &[Trace<'a>]) -> &'a str {
    let mut units = traces.iter().map(|t| t.unit);
    let first = units.next().unwrap_or_default();
    if units.all(|u| u == first) { first } else { "" }
}

/// Range of the finite values; widened for a flat line, with a margin on both sides.
fn spread(values: impl Iterator<Item = f64>, margin: f64) -> Option<(f64, f64)> {
    let (a, b) = values
        .filter(|v| v.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(v), b.max(v))
        });
    if a > b {
        return None;
    }
    let span = b - a;
    if span <= a.abs().max(b.abs()) * 1e-9 {
        let d = if a == 0.0 { 1.0 } else { a.abs() * 0.1 };
        return Some((a - d, b + d));
    }
    Some((a - span * margin, b + span * margin))
}

/// Ticks in 1-2-5 steps, and the step.
fn ticks(a: f64, b: f64, n: usize) -> (Vec<f64>, f64) {
    let raw = (b - a) / n.max(2) as f64;
    let mag = 10f64.powf(raw.log10().floor());
    let m = raw / mag;
    let k = [1.0, 2.0, 5.0]
        .into_iter()
        .find(|k| m <= k * 1.000001)
        .unwrap_or(10.0);
    let step = k * mag;
    let (i, j) = (
        (a / step - 1e-9).ceil() as i64,
        (b / step + 1e-9).floor() as i64,
    );
    // Never more than the plot can hold, even if rounding makes a step tiny.
    let j = j.min(i.saturating_add(200));
    ((i..=j).map(|i| i as f64 * step).collect(), step)
}

/// (log10 position, has label): decades are labeled; below two decades 2 and 5 are too.
fn log_ticks(a: f64, b: f64) -> Vec<(f64, bool)> {
    let narrow = b - a < 2.0;
    (a.floor() as i32..=b.ceil() as i32)
        .flat_map(|d| (1..10).map(move |m| (d as f64 + (m as f64).log10(), m)))
        .filter(|(v, _)| *v >= a - 1e-9 && *v <= b + 1e-9)
        .map(|(v, m)| (v, m == 1 || narrow && (m == 2 || m == 5)))
        .collect()
}

/// Thousands exponent for a value; 0 for units that take no prefix.
fn exponent(v: f64, unit: &str) -> i32 {
    if v == 0.0 || !v.is_finite() || matches!(unit, "dB" | "°" | "%") {
        return 0;
    }
    ((v.abs() * 1.0000001).log10() / 3.0)
        .floor()
        .clamp(-5.0, 4.0) as i32
}
fn with_unit(number: &str, e: i32, unit: &str) -> String {
    let prefix = ["f", "p", "n", "µ", "m", "", "k", "M", "G", "T"][(e + 5) as usize];
    let gap = if unit.is_empty() || unit == "°" || unit == "%" {
        ""
    } else {
        " "
    };
    format!("{number}{gap}{prefix}{unit}")
}
/// The thousands exponent and the prefix that suit a value.
pub fn prefix(v: f64, unit: &str) -> (i32, &'static str) {
    let e = exponent(v, unit);
    let all = ["f", "p", "n", "µ", "m", "", "k", "M", "G", "T"];
    (e, all[(e + 5) as usize])
}
/// Value with an SI prefix and four digits: 0.0047 → "4.7 mV".
pub fn si(v: f64, unit: &str) -> String {
    if !v.is_finite() {
        return "–".into();
    }
    let e = exponent(v, unit);
    let n = v / 1000f64.powi(e);
    let digits = match n.abs() {
        a if a >= 99.995 => 1,
        a if a >= 9.9995 => 2,
        _ => 3,
    };
    let s = format!("{n:.digits$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    // Less than the smallest prefix shows: plain zero.
    let (s, e) = if s == "-0" || s == "0" {
        ("0", 0)
    } else {
        (s, e)
    };
    with_unit(s, e, unit)
}
/// Label of an axis: all labels share the prefix of the largest value and show the digits of the step.
fn tick(v: f64, step: f64, largest: f64, unit: &str) -> String {
    let e = exponent(largest, unit);
    let k = 1000f64.powi(e);
    let digits = (-(step / k).log10() - 1e-9).ceil().clamp(0.0, 9.0) as usize;
    let s = format!("{:.digits$}", v / k);
    let zero = !s.contains(|c: char| c.is_ascii_digit() && c != '0');
    with_unit(if zero { "0" } else { &s }, e, unit)
}

/// Smallest and largest value of a slice; NaN is ignored.
fn reach(y: &[f64]) -> (f64, f64) {
    // Eight at a time: the compiler turns this into vector instructions.
    let mut lo = [f64::INFINITY; 8];
    let mut hi = [f64::NEG_INFINITY; 8];
    let (chunks, rest) = y.as_chunks::<8>();
    for c in chunks {
        for i in 0..8 {
            lo[i] = if c[i] < lo[i] { c[i] } else { lo[i] };
            hi[i] = if c[i] > hi[i] { c[i] } else { hi[i] };
        }
    }
    let lo = lo.iter().chain(rest).copied().fold(f64::INFINITY, f64::min);
    let hi = hi
        .iter()
        .chain(rest)
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    (lo, hi)
}

/// First, min, max and last per pixel column, so peaks are not lost. One sample on each side of the range
/// stays, so the line reaches the edges. `edge` is the value at a fraction of the width.
// shortcut: reads every visible sample per frame, needs a min/max pyramid far beyond a million points
fn decimate(
    x: &[f64],
    y: &[f64],
    range: (f64, f64),
    columns: usize,
    edge: &dyn Fn(f32) -> f64,
) -> Vec<(f64, f64)> {
    let n = x.len().min(y.len());
    let (x, y) = (&x[..n], &y[..n]);
    let from = x.partition_point(|v| *v < range.0).saturating_sub(1);
    let to = (x.partition_point(|v| *v <= range.1) + 1).min(n).max(from);
    if to - from <= columns * 4 {
        return x[from..to]
            .iter()
            .copied()
            .zip(y[from..to].iter().copied())
            .collect();
    }
    let mut out = Vec::with_capacity(columns * 4 + 8);
    let mut i = from;
    for c in 1..=columns + 1 {
        let end = if c > columns {
            to
        } else {
            let e = edge(c as f32 / columns as f32);
            i + x[i..to].partition_point(|v| *v < e)
        };
        let (xs, ys) = (&x[i..end], &y[i..end]);
        if let (Some(a), Some(b)) = (xs.first(), xs.last()) {
            let (lo, hi) = reach(ys);
            out.push((*a, ys[0]));
            if lo <= hi {
                // Rising or falling, whichever continues the line with the shorter jump.
                let up = ys[0] - lo <= hi - ys[0];
                out.extend(if up {
                    [(*a, lo), (*b, hi)]
                } else {
                    [(*a, hi), (*b, lo)]
                });
            }
            out.push((*b, ys[ys.len() - 1]));
        }
        i = end;
    }
    out
}

/// Straight between the two samples around `c`; `None` outside the trace.
pub fn sample(x: &[f64], y: &[f64], c: f64) -> Option<f64> {
    let i = x.partition_point(|v| *v < c);
    let (x1, y1) = (*x.get(i)?, *y.get(i)?);
    if x1 == c {
        return Some(y1);
    }
    let (x0, y0) = (*x.get(i.checked_sub(1)?)?, *y.get(i - 1)?);
    Some(y0 + (y1 - y0) * (c - x0) / (x1 - x0))
}

/// How often values fall into equal steps of `range`, with a line at their mean.
pub fn histogram(
    ui: &egui::Ui,
    area: Rect,
    title: &str,
    unit: &str,
    range: (f64, f64),
    counts: &[usize],
    mean: Option<f64>,
) {
    let t = Tokens::get(ui.ctx());
    let ink = EdaTokens::get(ui.ctx()).plot[0];
    let p = ui.painter_at(area);
    let font = FontId::proportional(TEXT);
    let top = area.top() + 24.0;
    let plot = Rect::from_min_max(
        pos2(area.left() + 12.0, top),
        area.max - vec2(12.0, X_LABELS),
    );
    let most = counts.iter().copied().max().unwrap_or_default();
    if most == 0 || plot.height() < 10.0 || range.1 <= range.0 {
        return;
    }
    let name = p.layout_no_wrap(title.into(), FontId::monospace(TEXT), t.text);
    p.galley(pos2(plot.left(), area.top() + 6.0), name, t.text);
    let step = plot.width() / counts.len() as f32;
    for (i, n) in counts.iter().enumerate().filter(|c| *c.1 > 0) {
        let x = plot.left() + step * i as f32;
        let height = plot.height() * *n as f32 / most as f32;
        let bar = Rect::from_min_max(
            pos2(x + 1.0, plot.bottom() - height),
            pos2(x + step - 1.0, plot.bottom()),
        );
        p.rect_filled(bar, 1.0, ink.gamma_multiply(0.75));
        let r = ui.interact(bar, ui.scope_id().with(("bar", i)), Sense::hover());
        let edge = |i: usize| range.0 + (range.1 - range.0) * i as f64 / counts.len() as f64;
        let runs = if *n == 1 { "run" } else { "runs" };
        r.on_hover_text(format!(
            "{n} {runs} from {} to {}",
            si(edge(i), unit),
            si(edge(i + 1), unit)
        ));
    }
    p.hline(plot.x_range(), plot.bottom(), Stroke::new(1.0, t.border));
    let y = plot.bottom() + 4.0;
    let ends = [
        (plot.left(), Align2::LEFT_TOP, range.0),
        (plot.right(), Align2::RIGHT_TOP, range.1),
    ];
    let mut free = plot.x_range();
    for (k, (x, align, v)) in ends.into_iter().enumerate() {
        let r = p.text(pos2(x, y), align, si(v, unit), font.clone(), t.text_dim);
        if k == 0 {
            free.min = r.right() + 8.0;
        } else {
            free.max = r.left() - 8.0;
        }
    }
    if let Some(m) = mean {
        let share = ((m - range.0) / (range.1 - range.0)) as f32;
        let x = plot.left() + plot.width() * share;
        p.vline(x, plot.y_range(), Stroke::new(1.5, t.text));
        let text = format!("mean {}", si(m, unit));
        let galley = p.layout_no_wrap(text, font, t.text);
        let half = galley.size().x / 2.0;
        if free.max - free.min > half * 2.0 {
            let x = x.clamp(free.min + half, free.max - half);
            p.galley(pos2(x - half, y), galley, t.text);
        }
    }
}

/// A single plot with one cursor and no stack: (name, x, y).
/// Empty series are not drawn but keep their color.
pub fn lines(
    ui: &mut egui::Ui,
    series: &[(&str, &[f64], &[f64])],
    x_unit: &str,
    log_x: bool,
    cursor: &mut Option<f64>,
) {
    let colors = EdaTokens::get(ui.ctx()).plot;
    let traces: Vec<_> = series
        .iter()
        .zip(colors.iter().cycle())
        .filter(|(s, _)| !s.1.is_empty() && !s.2.is_empty())
        .map(|(s, color)| Trace {
            name: s.0,
            x: s.1,
            y: s.2,
            unit: "",
            color: *color,
            faded: false,
        })
        .collect();
    let mut axis = Axis {
        cursors: [*cursor, None],
        ..Default::default()
    };
    let plot = Plot {
        traces: &traces,
        x_unit,
        log_x,
        x_labels: true,
        marker: None,
        selected: None,
    };
    show(ui, &plot, &mut axis);
    *cursor = axis.cursors[0];
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event as E, Modifiers};
    #[test]
    fn ticks_and_labels() {
        assert_eq!(
            ticks(0.0, 10.0, 5),
            (vec![0.0, 2.0, 4.0, 6.0, 8.0, 10.0], 2.0)
        );
        for (v, unit, want) in [
            (0.0047, "s", "4.7 ms"),
            (1000.0, "Hz", "1 kHz"),
            (999.96, "V", "1000 V"),
            (1e-6, "", "1µ"),
            (0.0, "V", "0 V"),
            (-0.00012345, "A", "-123.5 µA"),
            (0.0123, "dB", "0.012 dB"),
            (-45.0, "°", "-45°"),
            (f64::NAN, "V", "–"),
        ] {
            assert_eq!(si(v, unit), want);
        }
        assert_eq!(tick(0.0005, 0.0005, 0.002, "V"), "0.5 mV");
        assert_eq!(tick(0.001, 0.0005, 0.002, "V"), "1.0 mV");
        // Far zoomed in, neighbouring labels still differ.
        assert_eq!(tick(1.000_002, 1e-6, 1.000_01, "s"), "1.000002 s");
        assert_eq!(log_ticks(0.0, 3.0).iter().filter(|t| t.1).count(), 4);
        assert_eq!(
            spread([5.0, 5.0, f64::NAN].into_iter(), 0.1),
            Some((4.5, 5.5))
        );
        assert_eq!(spread([f64::NEG_INFINITY].into_iter(), 0.1), None);
    }
    #[test]
    fn decimation_keeps_every_peak() {
        let x: Vec<f64> = (0..100_000).map(f64::from).collect();
        let mut y = vec![0.0; x.len()];
        (y[55_555], y[70_001], y[3]) = (9.0, -7.0, f64::NAN);
        let edge = |f: f32| f64::from(f) * 99_999.0;
        let out = decimate(&x, &y, (0.0, 99_999.0), 500, &edge);
        assert!(out.len() <= 2010, "{}", out.len());
        assert!(out.iter().any(|p| p.1 == 9.0) && out.iter().any(|p| p.1 == -7.0));
        assert!(out.windows(2).all(|w| w[0].0 <= w[1].0));
        // Zoomed in, the samples themselves, one more on each side.
        let out = decimate(&x, &y, (10.5, 20.5), 500, &edge);
        assert_eq!((out.len(), out[0].0, out[11].0), (12, 10.0, 21.0));
        assert!(decimate(&[], &[], (0.0, 1.0), 500, &edge).is_empty());
    }
    #[test]
    fn sample_interpolates_and_stays_inside() {
        let (x, y) = ([0.0, 2.0, 2.0, 4.0], [0.0, 4.0, 8.0, 8.0]);
        assert_eq!(sample(&x, &y, 1.0), Some(2.0));
        assert_eq!(sample(&x, &y, 3.0), Some(8.0));
        assert_eq!(sample(&x, &y, 0.0), Some(0.0));
        assert_eq!((sample(&x, &y, 4.5), sample(&x, &y, -1.0)), (None, None));
    }

    fn frame(ctx: &egui::Context, axis: &mut Axis, log: bool, events: Vec<E>, m: Modifiers) {
        let events = std::iter::once(E::ModifiersChanged(m))
            .chain(events)
            .collect();
        let x: Vec<f64> = (1..=1000).map(f64::from).collect();
        let y: Vec<f64> = x.iter().map(|x| x.sin()).collect();
        let trace = Trace {
            name: "v(a)",
            x: &x,
            y: &y,
            unit: "V",
            color: Color32::RED,
            faded: false,
        };
        let plot = Plot {
            traces: &[trace],
            x_unit: "s",
            log_x: log,
            x_labels: true,
            marker: Some(3.0),
            selected: None,
        };
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 300.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            axis.begin();
            show(ui, &plot, axis);
        });
        out.textures_delta.clear();
    }
    fn button(pos: Pos2, pressed: bool, modifiers: Modifiers) -> E {
        E::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        }
    }
    fn drag(ctx: &egui::Context, axis: &mut Axis, a: Pos2, b: Pos2, m: Modifiers) {
        for e in [
            E::PointerMoved(a),
            button(a, true, m),
            E::PointerMoved(a + (b - a) / 2.0),
            E::PointerMoved(b),
            button(b, false, m),
        ] {
            frame(ctx, axis, false, vec![e], m);
        }
        frame(ctx, axis, false, vec![], m);
    }
    #[test]
    fn drag_zooms_shift_pans_and_cursors_move() {
        let ctx = egui::Context::default();
        let (mut axis, none) = (Axis::default(), Modifiers::NONE);
        frame(&ctx, &mut axis, false, vec![], none);
        drag(
            &ctx,
            &mut axis,
            pos2(200.0, 150.0),
            pos2(400.0, 150.0),
            none,
        );
        let (a, b) = axis.view.expect("zoomed");
        assert!(a > 100.0 && b < 600.0 && b - a > 200.0, "{a} {b}");
        drag(
            &ctx,
            &mut axis,
            pos2(300.0, 150.0),
            pos2(400.0, 150.0),
            Modifiers::SHIFT,
        );
        let (c, d) = axis.view.unwrap();
        assert!(c < a && ((d - c) - (b - a)).abs() < 1e-6);
        // A click sets A, Shift+click sets B, and a drag that starts on A moves it.
        drag(
            &ctx,
            &mut axis,
            pos2(300.0, 150.0),
            pos2(300.0, 150.0),
            none,
        );
        drag(
            &ctx,
            &mut axis,
            pos2(500.0, 150.0),
            pos2(500.0, 150.0),
            Modifiers::SHIFT,
        );
        let [Some(p), Some(q)] = axis.cursors else {
            panic!("{:?}", axis.cursors);
        };
        assert!(p > c && p < q && q < d);
        drag(
            &ctx,
            &mut axis,
            pos2(301.0, 150.0),
            pos2(400.0, 150.0),
            none,
        );
        assert!(axis.cursors[0].unwrap() > p && axis.view == Some((c, d)));
        assert!(axis.hover.is_some());
    }
    #[test]
    fn view_stays_inside_the_data() {
        let plot = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0));
        for (log, full) in [(false, (0.0, 10.0)), (true, (1.0, 1e6))] {
            let s = Scale::new(log, full, plot);
            assert_eq!(s.view((f64::NEG_INFINITY, f64::INFINITY), full), None);
            let span = s.range.1 - s.range.0;
            let (a, b) = s
                .view((s.range.0 - 1.0, s.range.0 - 1.0 + span / 2.0), full)
                .unwrap();
            assert!((a - full.0).abs() < 1e-9 && b < full.1);
            let (a, b) = s.view((s.range.0, s.range.0), full).unwrap();
            assert!(b > a);
        }
    }
    /// Run with `cargo test --release -p cc-canvas plot -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, only useful in release"]
    fn frame_time_with_a_million_points() {
        let n = 1_000_000;
        let x: Vec<f64> = (0..n).map(|i| f64::from(i) * 1e-6).collect();
        let y: Vec<Vec<f64>> = (1..=4)
            .map(|k| x.iter().map(|x| (x * 1e3 * f64::from(k)).sin()).collect())
            .collect();
        let traces: Vec<_> = y
            .iter()
            .map(|y| Trace {
                name: "v(a)",
                x: &x,
                y,
                unit: "V",
                color: Color32::RED,
                faded: false,
            })
            .collect();
        for count in [1, 4] {
            let ctx = egui::Context::default();
            let mut axis = Axis::default();
            let plot = Plot {
                traces: &traces[..count],
                x_unit: "s",
                log_x: false,
                x_labels: true,
                marker: None,
                selected: None,
            };
            let mut worst = 0.0_f64;
            for i in 0..30 {
                axis.view = Some((0.0, 1.0 - f64::from(i) * 1e-4));
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 700.0))),
                    ..Default::default()
                };
                let start = std::time::Instant::now();
                let mut out = ctx.run_ui(input, |ui| {
                    axis.begin();
                    show(ui, &plot, &mut axis);
                });
                out.textures_delta.clear();
                let meshes = ctx.tessellate(out.shapes, 2.0);
                let ms = start.elapsed().as_secs_f64() * 1e3;
                assert!(!meshes.is_empty());
                if i > 1 {
                    worst = worst.max(ms);
                }
            }
            println!("{count} x 1,000,000 points: worst frame {worst:.2} ms");
            assert!(worst < 16.0);
        }
    }
}
