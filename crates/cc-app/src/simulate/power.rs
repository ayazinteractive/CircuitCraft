//! What the parts take in this run, and which take more than they may.
use super::{Sim, si, value_row};
use cc_model::Project;
use cc_spice::power::{PartPower, parts};
use cc_ui::{dock, shell::Tone};
use egui::Ui;
use std::sync::Arc;

/// Redone only for another run or project.
#[derive(Default)]
pub struct Rows {
    of: Option<(u64, Arc<Project>)>,
    pub rows: Vec<PartPower>,
    notes: Vec<String>,
}
/// The results are those of the project.
pub fn show(ui: &mut Ui, sim: &mut Sim, p: &Arc<Project>) {
    let Some(d) = sim.data.as_ref().filter(|_| sim.family.is_none()) else {
        return;
    };
    let same = |(run, q): &(u64, Arc<Project>)| *run == sim.runs && Arc::ptr_eq(q, p);
    if !sim.power.of.as_ref().is_some_and(same) {
        let (rows, notes) = parts(p, d).unwrap_or_default();
        sim.power = Rows {
            of: Some((sim.runs, p.clone())),
            rows,
            notes,
        };
    }
    let all = &sim.power;
    if all.rows.is_empty() {
        return;
    }
    dock::section(ui, "Power of the parts", |ui| {
        for q in all.rows.iter().filter(|q| q.over()) {
            let limit = si(q.rating.unwrap_or_default(), "W");
            let text = format!(
                "{} takes {}, more than its {limit}",
                q.part,
                si(q.average, "W")
            );
            dock::note(ui, Tone::Warning, &text);
        }
        for n in &all.notes {
            dock::note(ui, Tone::Warning, n);
        }
        // The largest first, whether they take or give.
        let mut rows: Vec<_> = all.rows.iter().collect();
        rows.sort_by(|a, b| b.average.abs().total_cmp(&a.average.abs()));
        for q in rows.into_iter().take(8) {
            let rating = q
                .rating
                .map_or("no rating; set its field \"power\"".into(), |r| {
                    format!("rated for {}", si(r, "W"))
                });
            let tip = format!(
                "Peak {}, {rating}. Below zero it supplies power.",
                si(q.peak, "W")
            );
            value_row(ui, &q.part, &si(q.average, "W"), &tip);
        }
        let given: f64 = all
            .rows
            .iter()
            .map(|q| -q.average)
            .filter(|v| *v > 0.0)
            .sum();
        value_row(
            ui,
            "Supplied in total",
            &si(given, "W"),
            "By all parts that give power",
        );
    });
}
