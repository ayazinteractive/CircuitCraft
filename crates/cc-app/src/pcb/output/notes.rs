//! What the maker is told beside the layers: every change is a command of its own.
use crate::state::AppState;
use cc_model::*;
use cc_ui::{dock, forms, shell::Tone};
use serde_json::{Value, json};

const MASKS: [(&str, MaskColor); 5] = [
    ("Green", MaskColor::Green),
    ("Black", MaskColor::Black),
    ("White", MaskColor::White),
    ("Blue", MaskColor::Blue),
    ("Red", MaskColor::Red),
];
const SILKS: [(&str, SilkColor); 3] = [
    ("White", SilkColor::White),
    ("Black", SilkColor::Black),
    ("Yellow", SilkColor::Yellow),
];
/// A choice that can also be left open; gives back the new one.
fn choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    label: &str,
    all: &[(&str, T)],
    now: Option<T>,
) -> Option<Option<T>> {
    let mut names = vec!["Not specified"];
    names.extend(all.iter().map(|a| a.0));
    let hit = now.and_then(|n| all.iter().position(|a| a.1 == n));
    let mut i = hit.map_or(0, |i| i + 1);
    let changed = forms::choice_row(ui, label, &names, &mut i);
    changed.then(|| i.checked_sub(1).and_then(|i| all.get(i)).map(|a| a.1))
}
/// The list as the command takes it, with one class changed.
fn targets(f: &Fabrication, id: ClassId, new: Option<Impedance>) -> Value {
    let mut all = f.impedance.clone();
    all.remove(&id);
    all.extend(new.map(|n| (id, n)));
    let one = |(id, i): (&ClassId, &Impedance)| json!({"class": id, "ohms": i.ohms, "tolerance": i.tolerance, "pair": i.pair});
    json!({"impedance": all.iter().map(one).collect::<Vec<_>>()})
}
pub fn show(ui: &mut egui::Ui, s: &mut AppState, problem: &mut Option<String>) {
    let p = s.session.project().clone();
    let (Some(b), f) = (&p.board, &p.fabrication) else {
        return;
    };
    let mut run: Option<(&str, Value)> = None;
    dock::section(ui, "Finish", |ui| {
        let all = Surface::ALL.map(|x| (x.words(), x));
        if let Some(v) = choice(ui, "Surface finish", &all, f.surface) {
            run = Some((
                "fab.set",
                json!({"surface": v.map_or(json!("none"), |v| json!(v))}),
            ));
        }
        // The colour of the mask is what the canvas shows, so it always has one.
        let mut i = MASKS
            .iter()
            .position(|m| m.1 == b.finish.mask.unwrap_or_default())
            .unwrap_or_default();
        let names = MASKS.map(|m| m.0);
        if forms::choice_row(ui, "Solder mask", &names, &mut i) {
            run = Some(("board.finish", json!({"mask": MASKS[i].1})));
        }
        if let Some(v) = choice(ui, "Silkscreen", &SILKS, f.silk) {
            run = Some((
                "fab.set",
                json!({"silk": v.map_or(json!("none"), |v| json!(v))}),
            ));
        }
        let all = [("Class 1", 1), ("Class 2", 2), ("Class 3", 3)];
        if let Some(v) = choice(ui, "IPC-6012", &all, f.class) {
            run = Some(("fab.set", json!({"class": v.unwrap_or(0)})));
        }
    });
    dock::section(ui, "Controlled impedance", |ui| {
        if p.classes.is_empty() {
            dock::note(
                ui,
                Tone::Busy,
                "Net classes with a target are listed here. Make one under Rules.",
            );
        }
        for (id, c) in &p.classes {
            let now = f.impedance.get(id).copied();
            let mut on = now.is_some();
            if forms::check_row(ui, &c.name, &mut on) {
                let new = Impedance {
                    ohms: 50.0,
                    tolerance: 10.0,
                    pair: false,
                };
                run = Some(("fab.set", targets(f, *id, on.then_some(new))));
            }
            let Some(now) = now else { continue };
            ui.push_id(String::from(*id), |ui| {
                let (mut ohms, mut tolerance) = (Some(now.ohms), Some(now.tolerance));
                let mut new = now;
                let mut changed = forms::number_row(ui, "Target", &mut ohms, "Ω");
                changed |= forms::number_row(ui, "Tolerance ±", &mut tolerance, "%");
                changed |= forms::check_row(ui, "Differential pair", &mut new.pair);
                (new.ohms, new.tolerance) = (ohms.unwrap_or(0.0), tolerance.unwrap_or(0.0));
                if changed {
                    run = Some(("fab.set", targets(f, *id, Some(new))));
                }
            });
        }
    });
    dock::section(ui, "Notes", |ui| {
        let mut lines: Vec<String> = f.notes.lines().map(str::to_owned).collect();
        lines.push(String::new());
        let mut changed = false;
        for (i, l) in lines.iter_mut().enumerate() {
            changed |= forms::text_row(ui, &format!("Note {}", i + 1), l);
        }
        lines.retain(|l| !l.trim().is_empty());
        let notes = lines.join("\n");
        if changed && notes != f.notes {
            run = Some(("fab.set", json!({"notes": notes})));
        }
    });
    dock::section(ui, "What the maker reads", |ui| {
        let all = cc_fab::fabrication(&p);
        if all.is_empty() {
            dock::note(ui, Tone::Busy, "Nothing yet");
        }
        for (title, text) in all {
            forms::info_row(ui, title, &text);
        }
    });
    if let Some(e) = &problem {
        dock::note(ui, Tone::Error, e);
    }
    if let Some((id, v)) = run {
        *problem = s
            .run(id, v)
            .is_none()
            .then(|| s.notice.take().unwrap_or_default());
        ui.ctx().request_repaint();
    }
}
