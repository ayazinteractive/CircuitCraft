//! The measurements that belong to the project.
use super::{Kind, Sim, icon_button};
use crate::state::AppState;
use cc_canvas::plot::si;
use cc_look::tokens::Tokens;
use cc_model::{Measure, Measurement, Project};
use cc_spice::measure::{evaluate, fits};
use cc_ui::{dock, forms, shell::Tone};
use egui::Ui;
use serde_json::json;

const KINDS: [(Measure, &str); 19] = [
    (Measure::Value, "Value"),
    (Measure::Min, "Minimum"),
    (Measure::Max, "Maximum"),
    (Measure::PeakToPeak, "Peak to peak"),
    (Measure::Average, "Mean"),
    (Measure::Rms, "RMS"),
    (Measure::Period, "Period"),
    (Measure::Frequency, "Frequency"),
    (Measure::RiseTime, "Rise time"),
    (Measure::FallTime, "Fall time"),
    (Measure::Overshoot, "Overshoot"),
    (Measure::Gain, "Highest gain"),
    (Measure::Bandwidth, "Bandwidth"),
    (Measure::LowerCorner, "-3 dB, lower"),
    (Measure::UpperCorner, "-3 dB, upper"),
    (Measure::UnityGain, "Unity gain at"),
    (Measure::GainMargin, "Gain margin"),
    (Measure::PhaseMargin, "Phase margin"),
    (Measure::Thd, "Distortion (THD)"),
];
/// The new measurement being typed.
#[derive(Default)]
pub struct Draft {
    name: String,
    kind: usize,
    signal: String,
}
/// Name, value, whether it is a problem instead, and why the value may be off.
type Row = (String, String, bool, String);
/// Redone only when the results or the measurements change.
#[derive(Default)]
pub struct Rows {
    key: (u64, Vec<Measurement>),
    rows: Vec<Row>,
}

fn rows(sim: &mut Sim, p: &Project) {
    if (sim.saved.key.0, &sim.saved.key.1) == (sim.runs, &p.measurements) {
        return;
    }
    let row = |m: &Measurement| {
        // The thinned curves of a study would give slightly other numbers than its table.
        let d = sim.data.as_ref().filter(|_| sim.family.is_none())?;
        fits(m, &d.axis).ok()?;
        Some(match evaluate(d, m) {
            Ok(f) => {
                let note = f.note.unwrap_or_default();
                (m.name.clone(), si(f.value, &f.unit), false, note)
            }
            Err(e) => (m.name.clone(), e, true, String::new()),
        })
    };
    let none = |m: &Measurement| (m.name.clone(), String::new(), false, String::new());
    let rows = p
        .measurements
        .iter()
        .map(|m| row(m).unwrap_or_else(|| none(m)));
    sim.saved.rows = rows.collect();
    sim.saved.key = (sim.runs, p.measurements.clone());
}
pub fn show(ui: &mut Ui, s: &mut AppState, p: &Project) {
    rows(&mut s.sim, p);
    let mut command = None;
    dock::section(ui, "Saved measurements", |ui| {
        let t = Tokens::get(ui.ctx());
        if s.sim.saved.rows.is_empty() {
            let text = "Kept in the project. Every run, sweep and Monte Carlo reports them.";
            ui.add(egui::Label::new(egui::RichText::new(text).color(t.text_dim)).wrap());
        }
        for (name, value, problem, note) in &s.sim.saved.rows {
            ui.horizontal(|ui| {
                ui.set_height(Tokens::ROW);
                ui.add(egui::Label::new(name).truncate());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, "delete", "Delete this measurement", false) {
                        command = Some(("measure.delete", json!({"name": name})));
                    }
                    if *problem {
                        ui.colored_label(t.warning, "no value").on_hover_text(value);
                    } else if !note.is_empty() {
                        let text = egui::RichText::new(value).monospace().color(t.warning);
                        ui.label(text).on_hover_text(note);
                    } else {
                        ui.label(egui::RichText::new(value).monospace());
                    }
                });
            });
        }
        ui.add_space(4.0);
        let d = &mut s.sim.new_measure;
        if d.signal.is_empty() {
            d.signal = s.sim.selected.clone().unwrap_or_default();
        }
        forms::text_row(ui, "Name", &mut d.name);
        forms::choice_row(ui, "Measure", &KINDS.map(|k| k.1), &mut d.kind);
        forms::figure_row(ui, "Of signal", &mut d.signal);
        ui.add_space(4.0);
        if forms::push_button(ui, "Save measurement", false) {
            let (kind, label) = KINDS[d.kind.min(KINDS.len() - 1)];
            let name = match d.name.trim() {
                "" => format!("{label} of {}", d.signal),
                n => n.into(),
            };
            let m = json!({"name": name, "kind": kind, "signal": d.signal});
            command = Some(("measure.set", m));
        }
    });
    if let Some((id, ask)) = command {
        // The circuit is the same, so the results stay valid.
        let fresh = s.sim.revision == s.session.revision();
        if s.run(id, ask).is_some() {
            if fresh {
                s.sim.revision = s.session.revision();
            }
            if id == "measure.set" {
                s.sim.new_measure = Draft::default();
            }
        }
    }
}
/// The totals of a noise analysis and the parts that make most of it.
pub fn noise(ui: &mut Ui, sim: &Sim) {
    let Some(d) = sim.data.as_ref().filter(|d| Kind::of(d) == Kind::Noise) else {
        return;
    };
    if d.figures.is_empty() {
        return;
    }
    dock::section(ui, "Total noise", |ui| {
        let row = |ui: &mut Ui, label: &str, key: &str| {
            if let Some(f) = d.figures.get(key) {
                super::value_row(ui, label, &si(f.value, &f.unit), "RMS, over the whole band");
            }
        };
        row(ui, "As input noise", "inoise_total");
        row(ui, "At the output", "onoise_total");
        let mut parts: Vec<_> = d
            .figures
            .iter()
            .filter_map(|(k, f)| Some((k.strip_prefix("noise(")?.strip_suffix(')')?, f)))
            .collect();
        parts.sort_by(|a, b| b.1.value.total_cmp(&a.1.value));
        for (name, f) in parts.into_iter().take(8) {
            let tip = "The share of this part at the output";
            super::value_row(
                ui,
                &format!("  from {}", name.to_uppercase()),
                &si(f.value, &f.unit),
                tip,
            );
        }
        dock::note(ui, Tone::Plain, "Shares add as squares.");
    });
}
