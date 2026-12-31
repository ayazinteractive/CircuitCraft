//! The results of a sweep or Monte Carlo: a family of curves, their numbers and how these are spread.
use super::{Sim, data, parse};
use cc_canvas::plot::{self, si};
use cc_look::tokens::Tokens;
use cc_spice::{
    Figure, RunData,
    study::{Grid, Summary},
};
use cc_ui::{
    dock,
    table::{Column, table},
};
use egui::{Align, Align2, FontId, Layout, Sense, Ui, vec2};
use serde_json::Value;

pub struct Run {
    pub label: String,
    error: Option<String>,
    measures: Vec<Option<f64>>,
    pub data: Option<RunData>,
    /// In the scale of the plots.
    pub signals: Vec<data::Signal>,
}
pub struct Family {
    pub runs: Vec<Run>,
    pub measures: Vec<Summary>,
    /// Of a sweep over two values.
    pub grid: Option<Grid>,
    /// Monte Carlo, not a sweep.
    pub random: bool,
    pub log: bool,
    failed: usize,
    tolerances: usize,
    pub notes: Vec<String>,
    /// The table of the runs in place of the statistics.
    by_run: usize,
    pub measure: usize,
    pub run: usize,
}
impl Family {
    /// `None` when it is not the result of a study.
    pub fn read(v: &Value, log: bool) -> Option<Family> {
        let axis = &v["axis"];
        let runs = v["runs"].as_array()?.iter().map(|r| {
            let some = r["vectors"].as_object().is_some_and(|v| !v.is_empty());
            let curves = some && r["x"].as_array().is_some_and(|x| x.len() > 1);
            let data = curves.then(|| {
                let mut d = parse(r);
                d.axis = axis.as_str().unwrap_or_default().into();
                d
            });
            let measures = r["measures"].as_array().into_iter().flatten();
            Run {
                label: r["label"].as_str().unwrap_or_default().into(),
                error: r["error"].as_str().map(String::from),
                measures: measures.map(Value::as_f64).collect(),
                data,
                signals: Vec::new(),
            }
        });
        let runs: Vec<Run> = runs.collect();
        let random = runs.first().is_some_and(|r| r.label == "nominal");
        let notes = v["notes"].as_array().into_iter().flatten();
        Some(Family {
            measures: serde_json::from_value(v["measurements"].clone()).ok()?,
            grid: serde_json::from_value(v["grid"].clone()).ok(),
            failed: v["failed"].as_u64().unwrap_or_default() as usize,
            tolerances: v["tolerances"].as_object().map_or(0, |t| t.len()),
            notes: notes.filter_map(|n| n.as_str().map(String::from)).collect(),
            by_run: if v["grid"].is_object() {
                2
            } else {
                usize::from(!random)
            },
            measure: 0,
            run: runs.iter().position(|r| r.data.is_some()).unwrap_or(0),
            random,
            log,
            runs,
        })
    }
    /// The run that is drawn in full. Without curves it is the measurements over the swept value.
    pub fn data(&self, v: Option<&Value>) -> RunData {
        let own = self.runs.get(self.run).and_then(|r| r.data.clone());
        own.unwrap_or_else(|| {
            let mut out = RunData {
                axis: "sweep of".into(),
                ..RunData::default()
            };
            if self.random {
                return out;
            }
            if let Some(g) = &self.grid {
                return self.rows(g, out);
            }
            let at = v.and_then(|v| v["runs"].as_array()).into_iter().flatten();
            let at: Vec<Option<f64>> = at.map(|r| r["at"].as_f64()).collect();
            let mut order: Vec<(f64, &Run)> = at
                .into_iter()
                .zip(&self.runs)
                .filter_map(|(x, r)| Some((x?, r)))
                .collect();
            order.sort_by(|a, b| a.0.total_cmp(&b.0));
            out.x = order.iter().map(|o| o.0).collect();
            for (i, m) in self.measures.iter().enumerate() {
                let y = order.iter().map(|o| o.1.measures.get(i).copied().flatten());
                let y = y.map(|v| v.unwrap_or(f64::NAN)).collect();
                out.vectors.insert(m.name.clone(), y);
                let unit = m.unit.clone();
                out.figures.insert(
                    m.name.clone(),
                    Figure {
                        value: 0.0,
                        unit,
                        note: None,
                    },
                );
            }
            out
        })
    }
    /// One line over the first value for each of the second.
    fn rows(&self, g: &Grid, mut out: RunData) -> RunData {
        let mut order: Vec<(f64, usize)> = Vec::new();
        order.extend(
            g.columns
                .at
                .iter()
                .enumerate()
                .filter_map(|(i, x)| Some(((*x)?, i))),
        );
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.x = order.iter().map(|o| o.0).collect();
        for (k, m) in self.measures.iter().enumerate() {
            for (row, label) in g.rows.labels.iter().enumerate() {
                let run = |i: usize| self.runs.get(row * g.columns.labels.len() + i);
                let y = order
                    .iter()
                    .map(|o| run(o.1)?.measures.get(k).copied().flatten());
                let name = format!("{}, {label}", m.name);
                out.vectors
                    .insert(name.clone(), y.map(|v| v.unwrap_or(f64::NAN)).collect());
                let unit = m.unit.clone();
                let figure = Figure {
                    value: 0.0,
                    unit,
                    note: None,
                };
                out.figures.insert(name, figure);
            }
        }
        out
    }
    pub fn has_curves(&self) -> bool {
        self.runs.iter().any(|r| r.data.is_some())
    }
    /// One row for each sample of each run.
    pub fn curves_csv(&self, shown: &[String]) -> Result<String, String> {
        let mut out = String::new();
        for r in &self.runs {
            let Some(d) = &r.data else { continue };
            let all: Vec<_> = r
                .signals
                .iter()
                .filter(|q| shown.contains(&q.name))
                .collect();
            if all.is_empty() {
                continue;
            }
            let part = data::csv(d, &all, (f64::NEG_INFINITY, f64::INFINITY));
            let label = data::quote(r.label.clone());
            for (i, line) in part.lines().enumerate() {
                match (i, out.is_empty()) {
                    (0, true) => out = format!("run,{line}\n"),
                    (0, false) => {}
                    _ => out += &format!("{label},{line}\n"),
                }
            }
        }
        if out.is_empty() {
            return Err("these runs kept no curves, or none is shown; choose Runs".into());
        }
        Ok(out)
    }
    pub fn runs_csv(&self) -> String {
        let heads = self.measures.iter().map(|m| data::head(&m.name, &m.unit));
        let heads: Vec<_> = ["run".into()]
            .into_iter()
            .chain(heads)
            .chain(["problem".into()])
            .collect();
        let mut out = heads.join(",") + "\n";
        for r in &self.runs {
            let value = |i: usize| {
                r.measures
                    .get(i)
                    .copied()
                    .flatten()
                    .map_or(String::new(), |v| v.to_string())
            };
            let mut row = vec![data::quote(r.label.clone())];
            row.extend((0..self.measures.len()).map(value));
            row.push(data::quote(r.error.clone().unwrap_or_default()));
            out += &(row.join(",") + "\n");
        }
        out
    }
    pub fn statistics_csv(&self) -> String {
        let mut out =
            "measurement,unit,runs,nominal,mean,sigma,min,max,worst min,worst max\n".to_string();
        for m in &self.measures {
            let worst = m.worst.as_ref();
            let all = [
                m.nominal,
                m.mean,
                m.sigma,
                m.min,
                m.max,
                worst.and_then(|w| w.min),
                worst.and_then(|w| w.max),
            ];
            let all = all.map(|v| v.map_or(String::new(), |v| v.to_string()));
            let name = data::quote(m.name.clone());
            out += &format!("{name},{},{},{}\n", m.unit, m.count, all.join(","));
        }
        out
    }
    pub fn rebuild(&mut self, exprs: &[String], decibel: bool) {
        for r in &mut self.runs {
            if let Some(d) = &r.data {
                r.signals = data::signals(d, exprs, decibel).0;
            }
        }
    }
}

/// Values of one column with the unit and the prefix in its title, so that they sort as numbers.
fn column(values: &[Option<f64>], unit: &str) -> (String, Vec<String>) {
    let most = values
        .iter()
        .flatten()
        .fold(0.0, |a: f64, v| a.max(v.abs()));
    let (e, prefix) = plot::prefix(most, unit);
    let k = 1000_f64.powi(e);
    let unit = format!("{prefix}{unit}");
    let text = |v: &Option<f64>| v.map_or("–".into(), |v| format!("{:.4}", v / k));
    let title = if unit.is_empty() {
        unit
    } else {
        format!(" ({unit})")
    };
    (title, values.iter().map(text).collect())
}

/// The table of the runs or of the statistics, with the spread of the chosen measurement beside it.
pub fn show(ui: &mut Ui, sim: &mut Sim) {
    let t = Tokens::get(ui.ctx());
    let Some(f) = &mut sim.family else { return };
    let mut chosen = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    // The panel keeps its height when the table is short.
    ui.set_min_height(ui.available_height());
    ui.horizontal(|ui| {
        let views = ["Statistics", "Runs", "Map"];
        let n = if f.grid.is_some() { 3 } else { 2 };
        dock::tabs(ui, &views[..n], &mut f.by_run);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(12.0);
            let mut text = cc_look::text::count(f.runs.len() - usize::from(f.random), "run");
            if f.random {
                text += &format!(", {} varied", cc_look::text::count(f.tolerances, "part"));
            }
            ui.colored_label(t.text_dim, text);
            if f.failed > 0 {
                let why = f.runs.iter().find_map(|r| r.error.as_deref());
                ui.colored_label(t.warning, format!("{} failed", f.failed))
                    .on_hover_text(why.unwrap_or_default());
            }
        });
    });
    let number = |title| Column {
        title,
        share: 1.0,
        number: true,
    };
    // Without curves the middle of the workspace shows it, and a sweep is not spread by chance.
    if f.random && f.has_curves() {
        egui::Panel::right("sim_spread")
            .resizable(false)
            .exact_size(220.0)
            .frame(egui::Frame::NONE)
            .show(ui, |ui| histogram(ui, f));
    }
    if let (2, Some(g)) = (f.by_run, &f.grid) {
        if let Some(m) = f.measures.get(f.measure) {
            let all: Vec<_> = f
                .runs
                .iter()
                .map(|r| r.measures.get(f.measure).copied().flatten())
                .collect();
            let area = ui.available_rect_before_wrap().shrink2(vec2(12.0, 4.0));
            let (columns, rows) = (&g.columns.labels, &g.rows.labels);
            chosen = plot::more::map(ui, area, (&m.name, &m.unit), columns, rows, &all, f.run)
                .filter(|i| f.runs.get(*i).is_some_and(|r| r.data.is_some()));
        }
    } else if f.by_run == 1 {
        let columns: Vec<_> = f
            .measures
            .iter()
            .take(5)
            .enumerate()
            .map(|(i, m)| {
                let all: Vec<_> = f
                    .runs
                    .iter()
                    .map(|r| r.measures.get(i).copied().flatten())
                    .collect();
                let (unit, cells) = column(&all, &m.unit);
                (format!("{}{unit}", m.name), cells)
            })
            .collect();
        let mut heads = vec![Column {
            title: "Run",
            share: 1.2,
            number: false,
        }];
        heads.extend(columns.iter().map(|c| number(c.0.as_str())));
        let rows: Vec<Vec<String>> = f
            .runs
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let name = match r.error {
                    Some(_) => format!("{}: failed", r.label),
                    None => r.label.clone(),
                };
                let cells = columns.iter().filter_map(|c| c.1.get(i).cloned());
                std::iter::once(name).chain(cells).collect()
            })
            .collect();
        let on = f.has_curves().then_some(f.run);
        chosen = table(ui, "sim_runs", &heads, &rows, on)
            .filter(|i| f.runs.get(*i).is_some_and(|r| r.data.is_some()));
    } else {
        // In a narrow table the histogram beside it says the worst case.
        let worst = !f.has_curves() && f.measures.iter().any(|m| m.worst.is_some());
        let mut heads = vec![Column {
            title: "Measurement",
            share: 1.0,
            number: false,
        }];
        let names = [
            "Nominal",
            "Mean",
            "Sigma",
            "Min",
            "Max",
            "Worst min",
            "Worst max",
        ];
        let names = names
            .iter()
            .filter(|n| (**n != "Nominal" || f.random) && (worst || !n.starts_with("Worst")));
        heads.extend(names.map(|n| number(n)));
        let rows: Vec<Vec<String>> = f
            .measures
            .iter()
            .map(|m| {
                let text = |v: Option<f64>| v.map_or("–".into(), |v| si(v, &m.unit));
                let mut row = vec![m.name.clone()];
                row.extend(f.random.then(|| text(m.nominal)));
                row.extend([m.mean, m.sigma, m.min, m.max].map(text));
                if worst {
                    let w = m.worst.as_ref();
                    row.extend([w.and_then(|w| w.min), w.and_then(|w| w.max)].map(text));
                }
                row
            })
            .collect();
        if let Some(i) = table(ui, "sim_statistics", &heads, &rows, Some(f.measure)) {
            f.measure = i;
        }
    }
    if let Some(i) = chosen {
        f.run = i;
        sim.data = Some(f.data(None));
        sim.rebuild(true);
    }
}
/// How the chosen measurement is spread, and which parts move it most.
pub fn histogram(ui: &mut Ui, f: &Family) {
    let t = Tokens::get(ui.ctx());
    let Some(m) = f.measures.get(f.measure) else {
        return;
    };
    let Some(h) = &m.histogram else {
        ui.centered_and_justified(|ui| {
            ui.colored_label(t.text_dim, "Every run gives the same number.");
        });
        return;
    };
    let worst = m.worst.iter().flat_map(|w| &w.parts);
    let parts: Vec<_> = worst
        .take(3)
        .map(|(n, v)| format!("{n} {}", si(*v, &m.unit)))
        .collect();
    let mut lines = Vec::new();
    if let Some((a, b)) = m.worst.as_ref().and_then(|w| Some((w.min?, w.max?))) {
        lines.push(format!(
            "Worst case: {} to {}",
            si(a, &m.unit),
            si(b, &m.unit)
        ));
    }
    if !parts.is_empty() {
        lines.push(format!("Most influence: {}", parts.join(", ")));
    }
    let foot = 18.0 * lines.len() as f32;
    let size = vec2(
        ui.available_width(),
        (ui.available_height() - foot).max(60.0),
    );
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    plot::histogram(
        ui,
        rect,
        &m.name,
        &m.unit,
        (h.from, h.to),
        &h.counts,
        m.mean,
    );
    for text in lines {
        let (r, resp) = ui.allocate_exact_size(vec2(size.x, 18.0), Sense::hover());
        let at = r.left_center() + vec2(12.0, -2.0);
        let font = FontId::proportional(Tokens::SMALL);
        let mut job = egui::text::LayoutJob::simple_singleline(text, font, t.text_dim);
        job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 24.0);
        let galley = ui.painter().layout_job(job);
        let at = Align2::LEFT_CENTER.anchor_size(at, galley.size());
        ui.painter().galley(at.min, galley, t.text_dim);
        resp.on_hover_text(
            "Worst case: every part at the end of its tolerance that makes it worse. Influence: the change when \
             this part alone is at the top of its tolerance.",
        );
    }
}
