//! Plots without a shared axis: one signal over another, an eye, and a table of numbers as colors.
use super::{GUTTER, LEGEND, RIGHT, TEXT, X_LABELS, si, spread, tick, ticks};
use cc_look::tokens::{EdaTokens, Tokens};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};

/// Points in the order they are drawn; one that is not finite ends a line.
pub struct Curve<'a> {
    pub name: &'a str,
    pub points: Vec<(f64, f64)>,
    pub color: Color32,
}
/// Cuts a signal into pieces of `span` that start at `start` and lie over each other, `None` between them.
pub fn fold(x: &[f64], y: &[f64], start: f64, span: f64) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    if span <= 0.0 || !span.is_finite() {
        return out;
    }
    let gap = (f64::NAN, f64::NAN);
    let mut last: Option<(f64, f64, f64)> = None;
    for (x, y) in x.iter().zip(y) {
        let turn = ((x - start) / span).floor();
        if turn < 0.0 {
            continue;
        }
        // The line goes on to the edge and comes in at the other one.
        if let Some((x0, y0, before)) = last.filter(|l| l.2 != turn) {
            let at = |edge: f64| y0 + (y - y0) * (start + edge * span - x0) / (x - x0);
            out.extend([(span, at(before + 1.0)), gap, (0.0, at(turn))]);
        }
        out.push((x - start - turn * span, *y));
        last = Some((*x, *y, turn));
    }
    out
}
/// One signal over another. Both axes fit all points.
pub fn xy(ui: &egui::Ui, area: Rect, curves: &[Curve], x_unit: &str, y_unit: &str) {
    let t = Tokens::get(ui.ctx());
    let p = ui.painter_at(area);
    let plot = Rect::from_min_max(
        area.min + vec2(GUTTER, LEGEND + 4.0),
        area.max - vec2(RIGHT, X_LABELS),
    );
    let all = || curves.iter().flat_map(|c| &c.points);
    let (Some(a), Some(b)) = (
        spread(all().map(|q| q.0), 0.02),
        spread(all().map(|q| q.1), 0.06),
    ) else {
        return;
    };
    if plot.width() < 20.0 || plot.height() < 20.0 {
        return;
    }
    let share = |v: f64, r: (f64, f64)| ((v - r.0) / (r.1 - r.0)) as f32;
    let at = |q: (f64, f64)| -> Pos2 {
        pos2(
            plot.left() + share(q.0, a) * plot.width(),
            plot.bottom() - share(q.1, b) * plot.height(),
        )
    };
    let font = FontId::monospace(TEXT);
    let grid = Stroke::new(1.0, t.grid);
    let (marks, step) = ticks(a.0, a.1, (plot.width() / 90.0) as usize);
    for v in marks {
        let x = at((v, b.0)).x;
        p.vline(x, plot.y_range(), grid);
        let label = tick(v, step, a.0.abs().max(a.1.abs()), x_unit);
        let below = pos2(x, plot.bottom() + 4.0);
        p.text(below, Align2::CENTER_TOP, label, font.clone(), t.text_dim);
    }
    let (marks, step) = ticks(b.0, b.1, (plot.height() / 40.0) as usize);
    for v in marks {
        let y = at((a.0, v)).y;
        p.hline(plot.x_range(), y, grid);
        let label = tick(v, step, b.0.abs().max(b.1.abs()), y_unit);
        let left = pos2(plot.left() - 6.0, y);
        p.text(left, Align2::RIGHT_CENTER, label, font.clone(), t.text_dim);
    }
    let mut x = plot.left();
    let inside = p.with_clip_rect(plot);
    for c in curves {
        let name = pos2(x, area.top() + 4.0);
        x = p
            .text(name, Align2::LEFT_TOP, c.name, font.clone(), c.color)
            .right()
            + 14.0;
        let mut line: Vec<Pos2> = Vec::new();
        let draw = |line: &mut Vec<Pos2>| {
            let line = std::mem::take(line);
            if line.len() > 1 {
                inside.add(Shape::line(line, Stroke::new(1.3, c.color)));
            }
        };
        for q in &c.points {
            if !q.0.is_finite() || !q.1.is_finite() {
                draw(&mut line);
                continue;
            }
            // What is closer than a pixel is not seen.
            let here = at(*q);
            if line.last().is_none_or(|l| l.distance(here) > 0.7) {
                line.push(here);
            }
        }
        draw(&mut line);
    }
    let edge = Stroke::new(1.0, t.border);
    p.rect_stroke(plot, 0.0, edge, egui::StrokeKind::Inside);
}

/// The rows of numbers as colors, dark for the smallest. Returns the cell that was clicked.
pub fn map(
    ui: &egui::Ui,
    area: Rect,
    (title, unit): (&str, &str),
    columns: &[String],
    rows: &[String],
    values: &[Option<f64>],
    selected: usize,
) -> Option<usize> {
    let t = Tokens::get(ui.ctx());
    let ink = EdaTokens::get(ui.ctx()).plot[0];
    let p = ui.painter_at(area);
    let font = FontId::monospace(TEXT);
    let known = values.iter().flatten().copied().filter(|v| v.is_finite());
    let (low, high) = known.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
        (a.min(v), b.max(v))
    });
    let left = 118.0_f32.min(area.width() * 0.3);
    let plot = Rect::from_min_max(
        area.min + vec2(left, LEGEND + 6.0),
        area.max - vec2(12.0, X_LABELS),
    );
    if columns.is_empty() || rows.is_empty() || plot.width() < 20.0 || plot.height() < 10.0 {
        return None;
    }
    let range = if low <= high {
        format!("{title}: {} to {}", si(low, unit), si(high, unit))
    } else {
        format!("{title}: no run has it")
    };
    p.text(
        pos2(plot.left(), area.top() + 5.0),
        Align2::LEFT_TOP,
        range,
        font.clone(),
        t.text,
    );
    let cell = vec2(
        plot.width() / columns.len() as f32,
        plot.height() / rows.len() as f32,
    );
    let mut clicked = None;
    for (i, v) in values.iter().enumerate().take(columns.len() * rows.len()) {
        let (c, r) = (i % columns.len(), i / columns.len());
        // The first row stands at the bottom, as on an axis.
        let corner = pos2(
            plot.left() + cell.x * c as f32,
            plot.bottom() - cell.y * (r + 1) as f32,
        );
        let rect = Rect::from_min_size(corner, cell);
        let v = v.filter(|v| v.is_finite());
        let k = v.map(|v| {
            if high > low {
                (v - low) / (high - low)
            } else {
                0.5
            }
        });
        let color = k.map_or(t.canvas, |k| {
            t.panel.lerp_to_gamma(ink, 0.12 + 0.88 * k as f32)
        });
        // A small gap, as long as there is room for one.
        let gap = if cell.min_elem() > 6.0 { 0.5 } else { 0.0 };
        p.rect_filled(rect.shrink(gap), 0.0, color);
        if i == selected {
            let edge = Stroke::new(1.5, t.text);
            p.rect_stroke(rect, 0.0, edge, egui::StrokeKind::Inside);
        }
        let text = v.map_or("–".into(), |v| si(v, unit));
        if cell.x > 62.0 && cell.y > 15.0 {
            // Dark on a bright cell and the other way round.
            let sum = |c: Color32| u32::from(c.r()) * 3 + u32::from(c.g()) * 6 + u32::from(c.b());
            let ink = if sum(color) > 1275 {
                Color32::BLACK
            } else {
                Color32::WHITE
            };
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                &text,
                font.clone(),
                ink,
            );
        }
        let hit = ui.interact(rect, ui.scope_id().with(("cell", i)), Sense::click());
        let label = format!("{}, {}: {text}", columns[c], rows[r]);
        hit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        if hit.clicked() {
            clicked = Some(i);
        }
        hit.on_hover_text(label);
    }
    // As many labels as there is room for.
    let every = |size: f32, need: f32| ((need / size).ceil() as usize).max(1);
    for (c, name) in columns.iter().enumerate().step_by(every(cell.x, 110.0)) {
        let at = pos2(plot.left() + cell.x * (c as f32 + 0.5), plot.bottom() + 4.0);
        p.text(at, Align2::CENTER_TOP, name, font.clone(), t.text_dim);
    }
    let names = p.with_clip_rect(Rect::from_min_max(
        area.min,
        pos2(plot.left() - 4.0, area.bottom()),
    ));
    for (r, name) in rows.iter().enumerate().step_by(every(cell.y, 14.0)) {
        let at = pos2(plot.left() - 8.0, plot.bottom() - cell.y * (r as f32 + 0.5));
        names.text(at, Align2::RIGHT_CENTER, name, font.clone(), t.text_dim);
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_signal_is_folded_with_its_edges() {
        let x: Vec<f64> = (0..6).map(|i| f64::from(i) * 0.75).collect();
        let y: Vec<f64> = x.iter().map(|x| x * 2.0).collect();
        let all = fold(&x, &y, 0.0, 2.0);
        // 0, 0.75, 1.5, edge at 2 | 0, 0.25 ...
        assert_eq!(all[..4], [(0.0, 0.0), (0.75, 1.5), (1.5, 3.0), (2.0, 4.0)]);
        assert!(all[4].0.is_nan());
        assert_eq!(all[5..7], [(0.0, 4.0), (0.25, 4.5)]);
        assert!(
            all.iter()
                .all(|q| q.0.is_nan() || (0.0..=2.0).contains(&q.0))
        );
        assert!(fold(&x, &y, 0.0, 0.0).is_empty());
        assert_eq!(fold(&x, &y, 3.0, 2.0)[0], (0.0, 6.0));
    }
}
