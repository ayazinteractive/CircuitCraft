use cc_look::tokens::{EdaTokens, Tokens};
use egui::{Align2, FontId, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};

/// Line plot: (name, x, y). `log_x` is for Bode plots. Reads and writes the cursor position (x).
/// Empty series are not drawn but keep their color (hiding a signal does not recolor the others).
pub fn lines(
    ui: &mut egui::Ui,
    series: &[(&str, &[f64], &[f64])],
    x_unit: &str,
    log_x: bool,
    cursor: &mut Option<f64>,
) {
    let (area, resp) = ui.allocate_exact_size(
        ui.available_size().max(vec2(80.0, 60.0)),
        Sense::click_and_drag(),
    );
    if !ui.is_rect_visible(area) {
        return;
    }
    let (t, eda) = (Tokens::get(ui.ctx()), EdaTokens::get(ui.ctx()));
    let font = FontId::proportional(11.0);
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 0.0, t.canvas);

    let fx = |x: f64| if log_x { x.log10() } else { x };
    let xs = range(
        series.iter().flat_map(|s| s.1.iter().map(|&x| fx(x))),
        false,
    );
    let ys = range(series.iter().flat_map(|s| s.2.iter().copied()), true);
    let (Some((x0, x1)), Some((y0, y1))) = (xs, ys) else {
        let text = "No signals to show";
        painter.text(area.center(), Align2::CENTER_CENTER, text, font, t.text_dim);
        return;
    };

    // Legend and cursor values; a name that does not fit wraps to the next line.
    let mut at = area.min + vec2(56.0, 6.0);
    if let Some(c) = *cursor {
        let text = format!("x = {}", si(c, x_unit));
        at.x = painter
            .text(at, Align2::LEFT_TOP, text, font.clone(), t.text)
            .right()
            + 14.0;
    }
    for (i, (name, x, y)) in series.iter().enumerate() {
        if x.is_empty() || y.is_empty() {
            continue;
        }
        let value = cursor
            .and_then(|c| sample(x, y, c))
            .map(|v| format!(" = {}", si(v, "")));
        let text = format!("{name}{}", value.unwrap_or_default());
        let galley = painter.layout_no_wrap(text, font.clone(), t.text);
        if at.x + galley.size().x + 16.0 > area.right() && at.x > area.left() + 56.0 {
            at = pos2(area.left() + 56.0, at.y + 16.0);
        }
        let color = eda.plot[i % eda.plot.len()];
        painter.line_segment(
            [at + vec2(0.0, 7.0), at + vec2(12.0, 7.0)],
            Stroke::new(2.0, color),
        );
        let w = galley.size().x;
        painter.galley(at + vec2(16.0, 0.0), galley, t.text);
        at.x += w + 30.0;
    }

    let plot = Rect::from_min_max(
        pos2(area.left() + 56.0, at.y + 20.0),
        area.max - vec2(12.0, 22.0),
    );
    if plot.width() < 10.0 || plot.height() < 10.0 {
        return;
    }
    let px = |v: f64| plot.left() + ((v - x0) / (x1 - x0)) as f32 * plot.width();
    let py = |v: f64| plot.bottom() - ((v - y0) / (y1 - y0)) as f32 * plot.height();

    let grid = Stroke::new(1.0, t.grid_major);
    for v in ticks(y0, y1, (plot.height() / 36.0) as usize) {
        painter.hline(plot.x_range(), py(v), grid);
        let p = pos2(plot.left() - 5.0, py(v));
        painter.text(p, Align2::RIGHT_CENTER, si(v, ""), font.clone(), t.text_dim);
    }
    let x_ticks = if log_x {
        log_ticks(x0, x1)
    } else {
        let n = (plot.width() / 80.0) as usize;
        ticks(x0, x1, n).into_iter().map(|v| (v, true)).collect()
    };
    let mut free = f32::MIN;
    for (v, label) in x_ticks {
        let stroke = if label {
            grid
        } else {
            Stroke::new(1.0, t.grid)
        };
        painter.vline(px(v), plot.y_range(), stroke);
        if label && px(v) > free {
            let text = si(if log_x { 10f64.powf(v) } else { v }, x_unit);
            let p = pos2(px(v), plot.bottom() + 4.0);
            free = painter
                .text(p, Align2::CENTER_TOP, text, font.clone(), t.text_dim)
                .right()
                + 24.0;
        }
    }
    painter.rect_stroke(
        plot,
        0.0,
        Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );

    let clip = painter.with_clip_rect(plot);
    for (i, (_, x, y)) in series.iter().enumerate() {
        let pts = decimate(x.iter().zip(*y).map(|(&x, &y)| pos2(px(fx(x)), py(y))));
        clip.add(Shape::line(
            pts,
            Stroke::new(1.5, eda.plot[i % eda.plot.len()]),
        ));
    }

    if (resp.dragged() || resp.clicked())
        && let Some(p) = resp.interact_pointer_pos()
    {
        let f = ((p.x - plot.left()) / plot.width()).clamp(0.0, 1.0) as f64;
        let v = x0 + f * (x1 - x0);
        *cursor = Some(if log_x { 10f64.powf(v) } else { v });
    }
    if let Some(c) = *cursor {
        clip.vline(px(fx(c)), plot.y_range(), Stroke::new(1.0, t.accent));
    }
}

/// Range of the finite values; widened for a flat line, `pad` adds a 5% margin.
fn range(values: impl Iterator<Item = f64>, pad: bool) -> Option<(f64, f64)> {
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
    let d = if pad { span * 0.05 } else { 0.0 };
    Some((a - d, b + d))
}

/// Ticks in 1-2-5 steps.
fn ticks(a: f64, b: f64, n: usize) -> Vec<f64> {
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
    (i..=j).map(|i| i as f64 * step).collect()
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

/// Value with an SI prefix: 0.0047 → "4.7m".
fn si(v: f64, unit: &str) -> String {
    let e = if v == 0.0 || !v.is_finite() {
        0
    } else {
        ((v.abs() * 1.0000001).log10() / 3.0)
            .floor()
            .clamp(-5.0, 4.0) as i32
    };
    let prefix = ["f", "p", "n", "µ", "m", "", "k", "M", "G", "T"][(e + 5) as usize];
    let s = format!("{:.3}", v / 1000f64.powi(e));
    let s = s.trim_end_matches('0').trim_end_matches('.');
    let s = if s == "-0" { "0" } else { s };
    let gap = if unit.is_empty() { "" } else { " " };
    format!("{s}{gap}{prefix}{unit}")
}

/// First, min, max and last per pixel column, so peaks are not lost.
fn decimate(points: impl Iterator<Item = Pos2>) -> Vec<Pos2> {
    let mut out = Vec::new();
    let mut col: Option<[(usize, Pos2); 4]> = None;
    let mut flush = |c: [(usize, Pos2); 4]| {
        let mut c = c;
        c.sort_by_key(|p| p.0);
        let mut last = None;
        for (i, p) in c {
            if last != Some(i) {
                out.push(p);
            }
            last = Some(i);
        }
    };
    for q in points
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .enumerate()
    {
        match &mut col {
            Some(c) if c[0].1.x.floor() == q.1.x.floor() => {
                if q.1.y < c[1].1.y {
                    c[1] = q;
                }
                if q.1.y > c[2].1.y {
                    c[2] = q;
                }
                c[3] = q;
            }
            _ => {
                if let Some(c) = col.replace([q; 4]) {
                    flush(c);
                }
            }
        }
    }
    if let Some(c) = col {
        flush(c);
    }
    out
}

/// Linear interpolation at the cursor; a descending sweep works too.
fn sample(x: &[f64], y: &[f64], c: f64) -> Option<f64> {
    if let ([x], [y]) = (x, y) {
        return (*x == c).then_some(*y);
    }
    x.windows(2).zip(y.windows(2)).find_map(|(x, y)| {
        if c < x[0].min(x[1]) || c > x[0].max(x[1]) {
            return None;
        }
        let d = x[1] - x[0];
        Some(if d == 0.0 {
            y[1]
        } else {
            y[0] + (y[1] - y[0]) * (c - x[0]) / d
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plot_ticks_and_labels() {
        let t = ticks(0.0, 10.0, 5);
        assert_eq!(t, [0.0, 2.0, 4.0, 6.0, 8.0, 10.0]);
        assert_eq!(si(0.0047, "s"), "4.7 ms");
        assert_eq!(si(1000.0, "Hz"), "1 kHz");
        assert_eq!(si(1e-6, ""), "1µ");
        assert_eq!(si(0.0, ""), "0");
        assert_eq!(log_ticks(0.0, 3.0).iter().filter(|t| t.1).count(), 4);
        assert_eq!(range([5.0, 5.0].into_iter(), true), Some((4.5, 5.5)));
    }
    #[test]
    fn plot_decimation_keeps_peak() {
        let y = |i: i32| if i == 5555 { 9.0 } else { 0.0 };
        let out = decimate((0..10_000).map(|i| pos2(i as f32 / 100.0, y(i))));
        assert!(out.len() <= 400);
        assert!(out.iter().any(|p| p.y == 9.0));
    }
    #[test]
    fn plot_cursor_interpolates() {
        assert_eq!(sample(&[0.0, 2.0], &[0.0, 4.0], 1.0), Some(2.0));
        assert_eq!(sample(&[2.0, 0.0], &[4.0, 0.0], 1.0), Some(2.0));
        assert_eq!(sample(&[0.0, 2.0], &[0.0, 4.0], 3.0), None);
    }
}
