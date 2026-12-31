use crate::state::{AppState, Done};
use cc_look::tokens::Tokens;
use cc_model::Analysis;
use cc_ui::{
    forms::{self, Action},
    shell::{Button, Section, Tab},
    tree,
};
use egui::{Rect, Ui, UiBuilder, pos2};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Sim {
    pub data: Option<cc_spice::RunData>,
    pub revision: u64,
    pub cursor: Option<f64>,
    form: Form,
    hidden: BTreeSet<String>,
    selected: Option<String>,
    view: cc_canvas::schematic::State,
}

const KINDS: [(&str, &str); 4] = [
    ("sim.op", "Op"),
    ("sim.transient", "Transient"),
    ("sim.ac", "AC"),
    ("sim.dc", "DC sweep"),
];

/// The analysis settings being typed; numbers may be written like "10u" or "1meg".
struct Form {
    kind: usize,
    tran: [String; 3],
    ac: [String; 3],
    dc: [String; 4],
}
impl Default for Form {
    fn default() -> Self {
        Form {
            kind: 1,
            tran: ["10u", "10m", "0"].map(Into::into),
            ac: ["20", "1", "1meg"].map(Into::into),
            dc: ["V1", "0", "5", "0.1"].map(Into::into),
        }
    }
}
impl Form {
    fn analysis(&self) -> Result<Analysis, String> {
        let n = |label: &str, s: &str| {
            number(s).ok_or(format!(
                "{label}: \"{s}\" is not a number. Use a form like 10u or 1meg."
            ))
        };
        let positive = |label: &str, s: &str| match n(label, s)? {
            v if v > 0.0 => Ok(v),
            _ => Err(format!("{label} must be greater than zero")),
        };
        Ok(match self.kind {
            0 => Analysis::Op,
            1 => {
                let step = positive("Step", &self.tran[0])?;
                let stop = positive("Stop", &self.tran[1])?;
                let start = n("Start", &self.tran[2])?;
                if start < 0.0 || start >= stop {
                    return Err("Start must be at least 0 and less than Stop".into());
                }
                Analysis::Transient { step, stop, start }
            }
            2 => {
                let points = positive("Points/dec", &self.ac[0])?;
                let from_hz = positive("From", &self.ac[1])?;
                let to_hz = positive("To", &self.ac[2])?;
                if to_hz <= from_hz || points < 1.0 {
                    return Err(
                        "To must be greater than From, and Points/dec must be at least 1".into(),
                    );
                }
                Analysis::Ac {
                    points_per_decade: points as u32,
                    from_hz,
                    to_hz,
                }
            }
            _ => {
                let source = self.dc[0].trim().to_string();
                let step = n("Step", &self.dc[3])?;
                if source.is_empty() || step == 0.0 {
                    return Err("Enter a Source and a Step other than zero".into());
                }
                let (from, to) = (n("From", &self.dc[1])?, n("To", &self.dc[2])?);
                Analysis::DcSweep {
                    source,
                    from,
                    to,
                    step,
                }
            }
        })
    }
}

/// A SPICE number: m = milli, meg = mega.
fn number(s: &str) -> Option<f64> {
    let s = s.trim().to_lowercase().replace('µ', "u");
    let units = [
        ("meg", 1e6),
        ("t", 1e12),
        ("g", 1e9),
        ("k", 1e3),
        ("m", 1e-3),
        ("u", 1e-6),
        ("n", 1e-9),
        ("p", 1e-12),
        ("f", 1e-15),
    ];
    let (digits, k) = units
        .iter()
        .find_map(|(u, k)| s.strip_suffix(u).map(|d| (d, *k)))
        .unwrap_or((&s, 1.0));
    let v = digits.trim().parse::<f64>().ok()? * k;
    v.is_finite().then_some(v)
}

fn floats(v: &Value) -> Vec<f64> {
    let item = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    v.as_array()
        .map(|a| a.iter().map(item).collect())
        .unwrap_or_default()
}
fn parse(v: &Value) -> cc_spice::RunData {
    let map = |v: &Value| -> BTreeMap<String, Vec<f64>> {
        let entry = |(k, v): (&String, &Value)| (k.clone(), floats(v));
        v.as_object()
            .map(|o| o.iter().map(entry).collect())
            .unwrap_or_default()
    };
    cc_spice::RunData {
        axis: v["axis"].as_str().unwrap_or_default().into(),
        x: floats(&v["x"]),
        vectors: map(&v["vectors"]),
        phase: map(&v["phase"]),
        log: Vec::new(),
    }
}

fn run(s: &mut AppState) {
    let analysis = match s.sim.form.analysis() {
        Ok(a) => a,
        Err(e) => {
            s.notice = Some(e);
            return;
        }
    };
    let cmds = vec![(
        "sim.run".into(),
        serde_json::json!({ "analysis": analysis }),
    )];
    s.start("Simulating…", cmds, false, Default::default(), Done::Sim);
}
/// `revision` is the one the job started from; if the project changed later, the result shows as out of date.
pub fn finish(s: &mut AppState, v: &Value, revision: u64) {
    s.sim.data = Some(parse(v));
    s.sim.revision = revision;
    s.sim.cursor = None;
}

pub fn tabs(s: &AppState) -> Vec<Tab> {
    let button = |id: &str, label: &str, icon: &str, active| Button {
        id: id.into(),
        label: label.into(),
        icon: icon.into(),
        enabled: true,
        active,
    };
    let kinds = KINDS.iter().enumerate();
    vec![Tab {
        title: "Simulate".into(),
        sections: vec![
            Section {
                title: "Run".into(),
                buttons: vec![button("sim.run", "Run", "run", false)],
            },
            Section {
                title: "Analysis".into(),
                buttons: kinds
                    .map(|(i, (id, label))| button(id, label, "simulate", s.sim.form.kind == i))
                    .collect(),
            },
        ],
    }]
}

pub fn action(s: &mut AppState, id: &str) -> bool {
    if id == "sim.run" {
        run(s);
    } else if let Some(kind) = KINDS.iter().position(|k| k.0 == id) {
        s.sim.form.kind = kind;
    } else {
        return false;
    }
    true
}

pub fn show(ui: &mut Ui, s: &mut AppState) {
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, egui::Sense::hover());
    let left = full.left() + 210.0;
    let right = (full.right() - 270.0).max(left + 80.0);
    let split = full.top() + full.height() * 0.4;
    let part = |ui: &mut Ui, id: &str, x0, y0, x1, y1| {
        let r = Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
        let mut child = ui.new_child(UiBuilder::new().id_salt(id).max_rect(r));
        child.set_clip_rect(r.intersect(ui.clip_rect()));
        child
    };

    let project = s.session.project().clone();
    if let Some(sheet) = project.sheets.keys().next() {
        let mut top = part(ui, "sim_sheet", left, full.top(), right, split);
        if s.sim.view.tool.is_empty() {
            s.sim.view.tool = "select".into();
        }
        // The schematic here is view-only, so its events are ignored.
        cc_canvas::schematic::show(&mut top, &project, *sheet, &mut s.sim.view);
    }
    let stale = s.sim.data.is_some() && s.sim.revision != s.session.revision();
    waves(
        &mut part(ui, "sim_waves", left, split, right, full.bottom()),
        &mut s.sim,
        stale,
    );
    signals(
        &mut part(
            ui,
            "sim_signals",
            full.left(),
            full.top(),
            left,
            full.bottom(),
        ),
        &mut s.sim,
    );
    let mut side = part(
        ui,
        "sim_form",
        right,
        full.top(),
        full.right(),
        full.bottom(),
    );
    match settings(&mut side, &mut s.sim.form) {
        Some(Action::Apply | Action::Done) => run(s),
        Some(Action::Cancel) => {
            s.sim.form = Form {
                kind: s.sim.form.kind,
                ..Default::default()
            }
        }
        None => {}
    }
}

fn signals(ui: &mut Ui, sim: &mut Sim) {
    let names = sim.data.iter().flat_map(|d| d.vectors.keys());
    let rows: Vec<_> = names
        .map(|n| tree::Row {
            id: n.clone(),
            label: n.clone(),
            icon: "simulate".into(),
            depth: 0,
            open: None,
            visible: Some(!sim.hidden.contains(n)),
            selected: sim.selected.as_ref() == Some(n),
        })
        .collect();
    match tree::browser(ui, "Signals", &rows) {
        Some(tree::Event::Eye(id)) => {
            if !sim.hidden.remove(&id) {
                sim.hidden.insert(id);
            }
        }
        Some(tree::Event::Select(id)) => sim.selected = Some(id),
        _ => {}
    }
}

fn waves(ui: &mut Ui, sim: &mut Sim, stale: bool) {
    let t = Tokens::get(ui.ctx());
    if stale {
        ui.colored_label(
            t.warning,
            "These results are out of date: the project changed. Run the simulation again.",
        );
    }
    let Some(d) = &sim.data else {
        ui.colored_label(
            t.text_dim,
            "No results yet. Click Run to start the simulation.",
        );
        return;
    };
    // An operating point has no axis, so its values become a list.
    if d.x.len() < 2 {
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (name, v) in d.vectors.iter().filter(|v| !sim.hidden.contains(v.0)) {
                let unit = if name.starts_with('i') { "A" } else { "V" };
                let v = v.first().map_or("-".into(), |v| format!("{v:.6} {unit}"));
                forms::info_row(ui, name, &v);
            }
        });
        return;
    }
    let axis = d.axis.to_lowercase();
    let ac = !d.phase.is_empty() || axis.contains("freq");
    let unit = match () {
        _ if ac => "Hz",
        _ if axis.contains("time") => "s",
        _ => "",
    };
    // Voltage, current and phase get separate plots so units do not mix. Empty slices keep each color fixed.
    let pick =
        |from: &'_ BTreeMap<String, Vec<f64>>, keep: &dyn Fn(&str) -> bool| -> Vec<Vec<f64>> {
            let get = |n: &String| from.get(n).cloned().unwrap_or_default();
            let shown = |n: &String| !sim.hidden.contains(n) && keep(n);
            d.vectors
                .keys()
                .map(|n| if shown(n) { get(n) } else { Vec::new() })
                .collect()
        };
    let plots: Vec<_> = [
        ("Voltage (V)", pick(&d.vectors, &|n| !n.starts_with('i'))),
        ("Current (A)", pick(&d.vectors, &|n| n.starts_with('i'))),
        ("Phase (°)", pick(&d.phase, &|_| true)),
    ]
    .into_iter()
    .filter(|p| p.1.iter().any(|y| !y.is_empty()))
    .collect();
    if plots.is_empty() {
        ui.colored_label(t.text_dim, "All signals are hidden.");
    }
    let height = ui.available_height() / plots.len().max(1) as f32;
    for (title, ys) in &plots {
        ui.allocate_ui(egui::vec2(ui.available_width(), height - 4.0), |ui| {
            ui.colored_label(t.text_dim, *title);
            let series: Vec<_> = d
                .vectors
                .keys()
                .zip(ys)
                .map(|(n, y)| {
                    (
                        n.as_str(),
                        if y.is_empty() { &[][..] } else { &d.x[..] },
                        &y[..],
                    )
                })
                .collect();
            cc_canvas::plot::lines(ui, &series, unit, ac, &mut sim.cursor);
        });
    }
}

fn settings(ui: &mut Ui, f: &mut Form) -> Option<Action> {
    forms::tool_panel(ui, "simulate", "Analysis", |ui| {
        forms::choice_row(ui, "Type", &KINDS.map(|k| k.1), &mut f.kind);
        let (labels, values): (&[&str], &mut [String]) = match f.kind {
            0 => (&[], &mut []),
            1 => (&["Step (s)", "Stop (s)", "Start (s)"], &mut f.tran),
            2 => (&["Points/dec", "From (Hz)", "To (Hz)"], &mut f.ac),
            _ => (&["Source", "From", "To", "Step"], &mut f.dc),
        };
        for (label, value) in labels.iter().zip(values) {
            forms::text_row(ui, label, value);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simulate_numbers_and_form() {
        assert_eq!(number("1meg"), Some(1e6));
        assert_eq!(number("5m"), Some(0.005));
        assert_eq!(number("abc"), None);
        assert!((0..4).all(|kind| {
            Form {
                kind,
                ..Default::default()
            }
            .analysis()
            .is_ok()
        }));
        let bad = Form {
            tran: ["0", "1", "0"].map(Into::into),
            ..Default::default()
        };
        assert!(bad.analysis().is_err());
    }
    #[test]
    fn simulate_show_draws_every_state() {
        let project = cc_model::samples::divider();
        let mut s = AppState::new(cc_engine::Session::new(project));
        let ctx = egui::Context::default();
        let results = [
            serde_json::json!(null),
            serde_json::json!({"axis": "", "x": [], "vectors": {"v(a)": [1.0]}, "phase": {}}),
            serde_json::json!({"axis": "time", "x": [0.0, 1.0], "vectors": {"v(a)": [0.0, 5.0], "i(r1)": [0.0, null]}, "phase": {}}),
            serde_json::json!({"axis": "frequency", "x": [1.0, 1000.0], "vectors": {"v(a)": [1.0, 0.1]}, "phase": {"v(a)": [0.0, -90.0]}}),
        ];
        for r in results {
            s.sim.data = r.is_object().then(|| parse(&r));
            s.sim.revision = 99;
            s.sim.cursor = Some(1.0);
            let mut out = ctx.run_ui(Default::default(), |ui| show(ui, &mut s));
            out.textures_delta.clear();
            assert!(!out.shapes.is_empty());
        }
    }
    /// Never silent, even without ngspice: either a result or a notice.
    #[test]
    fn simulate_run_gives_data_or_notice() {
        let project = cc_model::samples::divider();
        let mut s = AppState::new(cc_engine::Session::new(project));
        assert!(action(&mut s, "sim.run"));
        while s.work.is_some() {
            s.poll_work();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        println!(
            "{:?} {:?}",
            s.notice,
            s.sim.data.as_ref().map(|d| (d.x.len(), d.vectors.keys()))
        );
        assert!(s.sim.data.is_some() != s.notice.is_some());
        assert!(!action(&mut s, "edit.undo"));
    }
}
