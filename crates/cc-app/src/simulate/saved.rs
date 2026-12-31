//! The measurements that belong to the project.
use super::{Kind, Sim, icon_button};
use crate::state::AppState;
use cc_canvas::plot::si;
use cc_look::tokens::Tokens;
use cc_model::{Measure, Measurement, Project};
use cc_spice::{
    expr::number,
    measure::{evaluate, fits},
};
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
    /// Where, or from and to.
    position: [String; 2],
}
impl Draft {
    #[cfg(test)]
    pub fn of(name: &str, kind: usize, signal: &str, position: [&str; 2]) -> Self {
        Draft {
            name: name.into(),
            kind,
            signal: signal.into(),
            position: position.map(Into::into),
        }
    }
    /// Is it read at one place? Then `at` counts, else the part of the run it looks at.
    fn labels(&self) -> &'static [&'static str] {
        match KINDS[self.kind.min(KINDS.len() - 1)].0 {
            Measure::Value => &["At"],
            Measure::Thd => &["Fundamental"],
            _ => &["From", "To"],
        }
    }
    fn ask(&self) -> Result<serde_json::Value, String> {
        let (kind, label) = KINDS[self.kind.min(KINDS.len() - 1)];
        let mut m = json!({"kind": kind, "signal": self.signal});
        let mut place = String::new();
        for (name, text) in self.labels().iter().zip(&self.position) {
            if text.trim().is_empty() {
                continue;
            }
            let v = number(text).ok_or(format!(
                "{name}: \"{text}\" is not a number. Use a form like 10u or 1meg."
            ))?;
            let key = if self.labels().len() == 1 {
                "at"
            } else {
                &name.to_lowercase()
            };
            m[key] = json!(v);
            place += &format!(" {} {}", name.to_lowercase(), text.trim());
        }
        if let (Some(a), Some(b)) = (m["from"].as_f64(), m["to"].as_f64())
            && a >= b
        {
            return Err("To must be greater than From".into());
        }
        m["name"] = json!(match self.name.trim() {
            "" => format!("{label} of {}{place}", self.signal),
            n => n.into(),
        });
        Ok(m)
    }
}
/// Name, value, whether it is a problem instead, and why the value may be off.
type Row = (String, String, bool, String);
/// Redone only when the results or the measurements change.
#[derive(Default)]
pub struct Rows {
    key: (u64, Vec<Measurement>),
    rows: Vec<Row>,
}

fn describe(m: &Measurement) -> String {
    let kind = KINDS.iter().find(|k| k.0 == m.kind).map_or("", |k| k.1);
    let mut out = format!("{kind} of {}", m.signal);
    for (word, v) in [("at", m.at), ("from", m.from), ("to", m.to)] {
        out += &v.map_or(String::new(), |v| format!(" {word} {}", si(v, "")));
    }
    out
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
    let mut problem = None;
    dock::section(ui, "Saved measurements", |ui| {
        let t = Tokens::get(ui.ctx());
        if s.sim.saved.rows.is_empty() {
            let text = "Kept in the project. Every run, sweep and Monte Carlo reports them.";
            ui.add(egui::Label::new(egui::RichText::new(text).color(t.text_dim)).wrap());
        }
        for (name, value, problem, note) in &s.sim.saved.rows {
            ui.horizontal(|ui| {
                ui.set_height(Tokens::ROW);
                let m = p.measurements.iter().find(|m| m.name == *name);
                ui.add(egui::Label::new(name).truncate())
                    .on_hover_text(m.map_or(String::new(), describe));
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
        for (label, text) in d.labels().iter().zip(&mut d.position) {
            forms::figure_row(ui, label, text);
        }
        ui.add_space(4.0);
        if forms::push_button(ui, "Save measurement", false) {
            match d.ask() {
                Ok(m) => command = Some(("measure.set", m)),
                Err(e) => problem = Some(e),
            }
        }
    });
    if let Some(e) = problem {
        s.warn(e);
    }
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
