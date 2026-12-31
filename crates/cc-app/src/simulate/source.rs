//! The value of a source as a form with a picture of its waveform.
use super::form::{parts, pick};
use crate::state::AppState;
use cc_canvas::plot::si;
use cc_look::tokens::{EdaTokens, Tokens};
use cc_model::{Project, SymbolId};
use cc_spice::wave::{SHAPES, Source};
use cc_ui::{dock, forms, shell::Tone};
use egui::{Align2, FontId, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};

/// The source with this designator: its symbols, element and value.
fn find(p: &Project, name: &str) -> Option<(Vec<SymbolId>, char, String)> {
    let all = p.sheets.values().flat_map(|s| &s.symbols);
    let mut all = all.filter(|(_, y)| y.designator == name).peekable();
    let (_, y) = all.peek()?;
    let part = p.parts.get(&y.part)?;
    let element = part.spice.as_ref()?.element.to_ascii_uppercase();
    let value = y.fields.get("value").or_else(|| part.fields.get("value"));
    let value = value.cloned().unwrap_or_default();
    Some((all.map(|x| *x.0).collect(), element, value))
}

pub fn show(ui: &mut Ui, s: &mut AppState, p: &Project) {
    let sources = parts(p, "VI");
    if sources.is_empty() {
        return;
    }
    let mut set = None;
    let name = &mut s.sim.source;
    dock::section(ui, "Source value", |ui| {
        pick(ui, "Source", &sources, name);
        let Some((ids, element, text)) = find(p, name) else {
            return;
        };
        // The drafts of the fields belong to this source.
        ui.push_id(&*name, |ui| {
            if let Some(next) = edit(ui, element, &text) {
                set = Some((ids, next));
            }
        });
    });
    match set {
        Some((_, Err(why))) => s.warn(why),
        Some((ids, Ok(value))) => {
            s.run(
                "schematic.set_fields",
                serde_json::json!({"ids": ids, "fields": {"value": value}}),
            );
        }
        None => {}
    }
}
/// The new value when something was changed, or why it cannot be.
fn edit(ui: &mut Ui, element: char, text: &str) -> Option<Result<String, String>> {
    let unit = if element == 'I' { "A" } else { "V" };
    let Some(mut q) = Source::parse(element, text) else {
        let mut raw = text.to_string();
        let changed = forms::text_row(ui, "Value", &mut raw) && raw != text;
        dock::note(
            ui,
            Tone::Warning,
            "This value is more than the form can show, so it is edited as text.",
        );
        return changed.then_some(Ok(raw));
    };
    let mut changed = false;
    let mut names = vec!["Constant"];
    names.extend(SHAPES.iter().map(|s| s.label));
    let mut i = q.wave.as_ref().map_or(0, |w| w.0 + 1);
    if forms::choice_row(ui, "Waveform", &names, &mut i) {
        changed = true;
        q.wave = i.checked_sub(1).map(|i| {
            let fresh: Vec<f64> = SHAPES[i].fields.iter().map(|f| f.2).collect();
            let points = vec![0.0, 0.0, 1e-3, 5.0];
            (i, if fresh.is_empty() { points } else { fresh })
        });
    }
    if q.wave.is_some() && q.problem().is_none() {
        preview(ui, &q, unit);
    }
    let mut number = |ui: &mut Ui, label: &str, v: &mut f64, unit: &str| {
        let mut now = Some(*v);
        if forms::number_row(ui, label, &mut now, unit) {
            *v = now.unwrap_or(*v);
            changed = true;
        }
    };
    if let Some((i, v)) = &mut q.wave {
        for (f, v) in SHAPES[*i].fields.iter().zip(v.iter_mut()) {
            number(ui, f.0, v, if f.1.is_empty() { unit } else { f.1 });
        }
    } else {
        number(ui, "DC value", &mut q.dc, unit);
    }
    let (mut size, mut phase) = q.ac.unwrap_or_default();
    number(ui, "AC amplitude", &mut size, unit);
    if size != 0.0 {
        number(ui, "AC phase", &mut phase, "°");
    }
    q.ac = (size != 0.0).then_some((size, phase));
    if let Some((_, v)) = q.wave.as_mut().filter(|w| SHAPES[w.0].fields.is_empty()) {
        let points = Source {
            wave: Some((SHAPES.len() - 1, v.clone())),
            ..Source::default()
        };
        let now = points.text();
        let now = now.trim_start_matches("PWL(").trim_end_matches(')');
        let mut list = now.to_string();
        if forms::figure_row(ui, "Time, value", &mut list) && list != now {
            match Source::parse(element, &format!("PWL({list})")).and_then(|q| q.wave) {
                Some((_, points)) => (*v, changed) = (points, true),
                None => {
                    let text = "Write pairs of time and value, such as 0 0 1m 5";
                    return Some(Err(text.into()));
                }
            }
        }
    }
    if !changed {
        return None;
    }
    Some(match q.problem() {
        Some(why) => Err(why.into()),
        None => Ok(q.text()),
    })
}
/// The waveform over the time that shows its shape.
fn preview(ui: &mut Ui, q: &Source, unit: &str) {
    let t = Tokens::get(ui.ctx());
    ui.add_space(4.0);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Waveform"));
    let edge = Stroke::new(1.0, t.border);
    let p = ui.painter_at(rect);
    p.rect(rect, Tokens::RADIUS, t.canvas, edge, StrokeKind::Inside);
    let span = q.span();
    let n = (rect.width() * 2.0) as usize;
    let values: Vec<f64> = (0..=n).map(|i| q.at(span * i as f64 / n as f64)).collect();
    let (lo, hi) = values
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(*v), b.max(*v))
        });
    let font = FontId::monospace(Tokens::SMALL);
    let left = rect.left() + 6.0;
    p.text(
        pos2(left, rect.top() + 4.0),
        Align2::LEFT_TOP,
        si(hi, unit),
        font.clone(),
        t.text_dim,
    );
    p.text(
        pos2(left, rect.bottom() - 4.0),
        Align2::LEFT_BOTTOM,
        si(lo, unit),
        font.clone(),
        t.text_dim,
    );
    p.text(
        rect.right_bottom() - vec2(6.0, 4.0),
        Align2::RIGHT_BOTTOM,
        si(span, "s"),
        font,
        t.text_dim,
    );
    let area = rect.shrink2(vec2(6.0, 20.0));
    let line = values.iter().enumerate().map(|(i, v)| {
        let up = if hi > lo { (v - lo) / (hi - lo) } else { 0.5 };
        pos2(
            area.left() + area.width() * i as f32 / n as f32,
            area.bottom() - area.height() * up as f32,
        )
    });
    let ink = EdaTokens::get(ui.ctx()).plot[0];
    p.add(Shape::line(line.collect(), Stroke::new(1.5, ink)));
    ui.add_space(4.0);
}
