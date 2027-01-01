//! The Simulate workspace: runs an analysis and reads its plots.
mod data;
mod family;
mod flow;
mod form;
mod log;
mod power;
mod saved;
mod source;
mod strip;
mod view;
use crate::state::{AppState, Done};
use cc_canvas::plot::{self, si};
use cc_look::tokens::{EdaTokens, Tokens};
use cc_model::Project;
use cc_spice::{expr, measure};
use cc_ui::{
    dock, forms,
    shell::{self, Button, Section, Status, Tab, Tone},
};
use data::{Group, Kind, Pane, Signal};
use egui::{Align2, Color32, FontId, Rect, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use form::{Form, KINDS};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// The space between two plots, which is also the handle that resizes them.
const SPLIT: f32 = 7.0;
const PLOT_MIN: f32 = 90.0;
/// More voltages than this start hidden; the filter finds them.
const SHOWN: usize = 8;

/// Colors by signal name; the lowest free one, so signals shown together differ.
#[derive(Clone, Debug, Default)]
pub struct Palette(BTreeMap<String, usize>);
impl Palette {
    fn get(&self, base: &str, eda: &EdaTokens) -> Color32 {
        let i = self.0.get(base).copied().unwrap_or_default();
        eda.plot[i % eda.plot.len()]
    }
    /// Keeps the colors of these names, frees the others and gives new ones to the rest.
    fn assign(&mut self, bases: &[String]) {
        self.0.retain(|n, _| bases.contains(n));
        for b in bases {
            if !self.0.contains_key(b) {
                let free = (0..).find(|i| !self.0.values().any(|v| v == i));
                self.0.insert(b.clone(), free.unwrap_or_default());
            }
        }
    }
}

/// Measurements are redone only when what they describe changes.
#[derive(Clone, Debug, PartialEq)]
struct Measured {
    key: (String, (f64, f64), u64),
    rows: Vec<(&'static str, String, &'static str)>,
}

pub struct Sim {
    pub data: Option<cc_spice::RunData>,
    pub revision: u64,
    pub cursor: Option<f64>,
    form: Form,
    signals: Vec<Signal>,
    /// Expressions without a result, and why.
    failed: Vec<(String, String)>,
    exprs: Vec<String>,
    draft: String,
    problem: Option<String>,
    panes: Vec<Pane>,
    colors: Palette,
    selected: Option<String>,
    filter: String,
    axis: plot::Axis,
    linear: bool,
    /// An earlier run, drawn faded behind the current one.
    reference: Option<(cc_spice::RunData, Vec<Signal>)>,
    /// Counts results, so cached measurements are not kept too long.
    runs: u64,
    measured: Option<Measured>,
    strip: strip::Strip,
    strip_open: bool,
    /// The largest voltage and current of the run.
    strongest: (f64, f64),
    log: Vec<log::Entry>,
    raw: String,
    failure: bool,
    waiting: bool,
    csv: Option<String>,
    /// What the CSV file holds, of `TABLES`.
    table: usize,
    view: view::View,
    power: power::Rows,
    /// This file exists and a second click overwrites it.
    confirm: Option<PathBuf>,
    /// The runs of a sweep or Monte Carlo; `data` is the one drawn in full.
    family: Option<family::Family>,
    /// Runs done and to do of the job that is running.
    progress: Arc<[AtomicUsize; 2]>,
    /// The nets of the schematic at this revision.
    nets: (Option<u64>, Vec<String>),
    /// The source in the form for its value.
    source: String,
    saved: saved::Rows,
    new_measure: saved::Draft,
    /// The view of the right dock: what to run, or what came out.
    side: usize,
}
impl Default for Sim {
    fn default() -> Self {
        Sim {
            data: None,
            revision: 0,
            cursor: None,
            form: Form::default(),
            signals: Vec::new(),
            failed: Vec::new(),
            exprs: Vec::new(),
            draft: String::new(),
            problem: None,
            panes: Vec::new(),
            colors: Palette::default(),
            selected: None,
            filter: String::new(),
            axis: Default::default(),
            linear: false,
            reference: None,
            runs: 0,
            measured: None,
            strip: Default::default(),
            strip_open: true,
            strongest: (1.0, 1.0),
            log: Vec::new(),
            raw: String::new(),
            failure: false,
            waiting: false,
            csv: None,
            table: 0,
            view: Default::default(),
            power: Default::default(),
            confirm: None,
            family: None,
            progress: Default::default(),
            nets: (None, Vec::new()),
            source: String::new(),
            saved: Default::default(),
            new_measure: Default::default(),
            side: 0,
        }
    }
}
impl Sim {
    fn know(&mut self, p: &Project, revision: u64) {
        if self.nets.0 != Some(revision) {
            let nets = cc_net::extract(p).0.into_iter().filter(|n| !n.is_ground);
            self.nets = (Some(revision), nets.map(|n| n.name.0).collect());
        }
    }
    fn kind(&self) -> Option<Kind> {
        self.data.as_ref().map(Kind::of)
    }
    fn signal(&self, name: &str) -> Option<&Signal> {
        self.signals.iter().find(|s| s.name == name)
    }
    fn shown(&self, name: &str) -> bool {
        self.panes.iter().any(|p| p.names.iter().any(|n| n == name))
    }
    /// The visible part of the x axis.
    fn range(&self) -> Option<(f64, f64)> {
        let x = &self.data.as_ref()?.x;
        self.axis.view.or(Some((*x.first()?, *x.last()?)))
    }
    fn recolor(&mut self) {
        let names = self.panes.iter().flat_map(|p| &p.names);
        let mut bases: Vec<String> = Vec::new();
        for s in names.filter_map(|n| self.signal(n)) {
            if !bases.contains(&s.base) {
                bases.push(s.base.clone());
            }
        }
        self.colors.assign(&bases);
        if !self.selected.as_ref().is_some_and(|n| self.shown(n)) {
            let first = self.panes.iter().find_map(|p| p.names.first());
            self.selected = first.cloned();
        }
    }
    /// Shows a signal in the first plot with its unit, or hides it everywhere.
    fn toggle(&mut self, name: &str) {
        if self.shown(name) {
            for p in &mut self.panes {
                p.names.retain(|n| n != name);
            }
            self.panes.retain(|p| !p.names.is_empty());
        } else if let Some(unit) = self.signal(name).map(|s| s.unit.clone()) {
            let same = |p: &Pane| {
                let first = p.names.first().and_then(|n| self.signal(n));
                first.is_some_and(|s| s.unit == unit)
            };
            match self.panes.iter().position(same) {
                Some(i) => self.panes[i].names.push(name.into()),
                None => self.panes.push(Pane::new(vec![name.into()])),
            }
            self.selected = Some(name.into());
        }
        self.recolor();
    }
    fn new_plot(&mut self, name: &str) {
        self.panes.push(Pane::new(vec![name.into()]));
        self.selected = Some(name.into());
        self.recolor();
    }
    /// Builds the signals again after a run, a new expression or a change of the scale.
    /// `keep`: the plots stay as they are, except for what no longer exists.
    fn rebuild(&mut self, keep: bool) {
        let Some(d) = &self.data else { return };
        let bases: Vec<String> = {
            let names = self.panes.iter().flat_map(|p| &p.names);
            let mut all: Vec<_> = names
                .filter_map(|n| self.signal(n))
                .map(|s| s.base.clone())
                .collect();
            all.dedup();
            all
        };
        (self.signals, self.failed) = data::signals(d, &self.exprs, !self.linear);
        if let Some((d, signals)) = &mut self.reference {
            *signals = data::signals(d, &self.exprs, !self.linear).0;
        }
        if let Some(f) = &mut self.family {
            f.rebuild(&self.exprs, !self.linear);
        }
        if keep {
            let known = |n: &String| self.signals.iter().any(|s| s.name == *n);
            for p in &mut self.panes {
                p.names.retain(|n| known(n));
            }
            self.panes.retain(|p| !p.names.is_empty());
        } else {
            self.panes = data::arrange(&self.signals, &bases);
        }
        if self.panes.is_empty() {
            // Over a swept value everything is a calculated number.
            let want = match self.kind() {
                Some(Kind::Sweep) => Group::Calculated,
                _ => Group::Voltage,
            };
            let volts = self.signals.iter().filter(|s| s.group == want);
            let mut volts: Vec<_> = volts.take(SHOWN).map(|s| s.base.clone()).collect();
            if volts.is_empty() {
                // An impedance.
                let all = self.signals.iter().filter(|s| s.group == Group::Calculated);
                volts = all.take(SHOWN).map(|s| s.base.clone()).collect();
            }
            self.panes = data::arrange(&self.signals, &volts);
        }
        self.runs += 1;
        self.recolor();
    }
    /// The expression in the field becomes a signal, or the reason why not is shown below it.
    fn add_expression(&mut self) {
        let text = self.draft.trim().to_string();
        self.problem = expr::parse(&text).err();
        if self.problem.is_none() && self.signal(&text).is_some() {
            self.problem = Some("This trace exists already".into());
        }
        if self.problem.is_some() {
            return;
        }
        self.exprs.push(text.clone());
        self.rebuild(true);
        if let Some(i) = self.failed.iter().position(|f| f.0 == text) {
            self.exprs.pop();
            self.problem = Some(self.failed.remove(i).1);
            return;
        }
        self.draft.clear();
        if !self.shown(&text) {
            self.toggle(&text);
        }
    }
    fn remove_expression(&mut self, text: &str) {
        self.exprs.retain(|e| e != text);
        self.rebuild(true);
    }
}

const NO_AC: &str = "Every AC result is zero, because no source has an AC value. Give one source an AC amplitude, usually 1, under Source value.";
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
    let lines = v["log"].as_array().into_iter().flatten();
    let mut d = cc_spice::RunData {
        axis: v["axis"].as_str().unwrap_or_default().into(),
        x: floats(&v["x"]),
        vectors: map(&v["vectors"]),
        phase: map(&v["phase"]),
        window: v["window"].as_str().unwrap_or_default().into(),
        down: false,
        figures: serde_json::from_value(v["figures"].clone()).unwrap_or_default(),
        log: lines.filter_map(|l| l.as_str().map(String::from)).collect(),
    };
    // Plots and measurements expect a rising axis; a sweep may run down.
    if d.x.first() > d.x.last() {
        d.down = true;
        let all = d.vectors.values_mut().chain(d.phase.values_mut());
        all.chain([&mut d.x]).for_each(|y| y.reverse());
    }
    d
}

/// The curves a family of runs keeps: the plotted ones, or the first nets.
fn kept(sim: &Sim) -> Vec<String> {
    // The densities of noise have names of their own.
    if sim.form.kind == 4 {
        return ["onoise", "inoise"].map(Into::into).into();
    }
    let known = sim
        .kind()
        .is_some_and(|k| !matches!(k, Kind::Noise | Kind::Sweep));
    let mut out: Vec<String> = Vec::new();
    for q in sim.panes.iter().flat_map(|p| &p.names).filter(|_| known) {
        if let Some(q) = sim.signal(q).filter(|q| !out.contains(&q.base)) {
            out.push(q.base.clone());
        }
    }
    if out.is_empty() {
        out = sim.nets.1.iter().map(|n| format!("v({n})")).collect();
    }
    out.truncate(SHOWN);
    out
}
/// The form shows the analysis of the project.
fn follow(s: &mut AppState) {
    s.sim.know(s.session.project(), s.session.revision());
    s.sim.form.follow(s.session.project(), &s.sim.nets.1);
}
/// What the user set in the form becomes the analysis of the project.
fn keep(s: &mut AppState) {
    let Some(a) = s.sim.form.changed() else {
        return;
    };
    // The circuit is the same, so the results stay valid.
    let fresh = s.sim.revision == s.session.revision();
    if s.run("sim.set_analysis", serde_json::json!({"analysis": a}))
        .is_some()
        && fresh
    {
        s.sim.revision = s.session.revision();
    }
}
fn run(s: &mut AppState) {
    follow(s);
    let project = s.session.project().clone();
    s.sim.form.fill(&project, &s.sim.nets.1);
    keep(s);
    if let Some(e) = s.sim.form.problem.clone() {
        s.warn(e);
        return;
    }
    let (id, ask) = match s.sim.form.request(&project, &kept(&s.sim)) {
        Ok(a) => a,
        Err(e) => {
            s.warn(e);
            return;
        }
    };
    let busy = s.work.is_some();
    let access = cc_engine::Access::default();
    let progress = access.progress.clone();
    let cmds = vec![(id.into(), ask)];
    s.start("Simulating…", cmds, false, access, Done::Sim);
    if !busy {
        (s.sim.waiting, s.sim.progress) = (true, progress);
    }
}
/// `revision` is the one the job started from; if the project changed later, the result shows as out of date.
pub fn finish(s: &mut AppState, v: &Value, revision: u64) {
    let sim = &mut s.sim;
    // Only one kind of result is shown, so an old family never stands beside a new run.
    let first = sim.family.is_none();
    let log = matches!(sim.form.repeat, 1 | 3) && sim.form.vary[0].log;
    sim.family = family::Family::read(v, log);
    if let (Some(f), Some(text)) = (&mut sim.family, answer(v)) {
        f.notes.insert(0, text.clone());
        s.notice = Some(text);
    }
    let d = match &sim.family {
        Some(f) => f.data(Some(v)),
        None => parse(v),
    };
    if sim.family.is_some() && first {
        // The curves and the table need the room.
        sim.strip_open = false;
    }
    let same = sim.kind() == Some(Kind::of(&d));
    let ends = |d: &cc_spice::RunData| (d.x.first().copied(), d.x.last().copied());
    if !same || sim.data.as_ref().map(ends) != Some(ends(&d)) {
        sim.axis = Default::default();
        sim.strip.at = None;
    }
    sim.strip.playing = false;
    sim.strongest = strip::strongest(&d);
    // The engine leaves the log out of a good result, so what can be known is said here.
    let mut lines = d.log.join("\n");
    if d.log.is_empty() {
        let project = s.session.project().expanded();
        let leads = project.leads();
        let all = project.sheets.values();
        let all = all.flat_map(|q| &q.symbols);
        for y in all.filter(|y| leads.get(y.0) == Some(y.0)) {
            let part = project.parts.get(&y.1.part);
            if part.is_some_and(|q| q.spice.is_none() && q.prefix != "#PWR") {
                lines += &format!("{} has no simulation model, skipped\n", y.1.designator);
            }
        }
    }
    sim.log = log::explain(&lines);
    // What a study has to say about its numbers is not a message of ngspice: all of it is shown.
    let notes = sim.family.iter().flat_map(|f| &f.notes);
    sim.log.extend(notes.map(|n| log::Entry {
        error: false,
        text: n.clone(),
    }));
    let silent = |d: &cc_spice::RunData| {
        !d.vectors.is_empty() && d.vectors.values().flatten().all(|v| *v == 0.0)
    };
    if Kind::of(&d) == Kind::Ac && silent(&d) {
        sim.log.push(log::Entry {
            error: false,
            text: NO_AC.into(),
        });
    }
    (sim.raw, sim.failure, sim.waiting) = (lines, false, false);
    sim.data = Some(d);
    sim.revision = revision;
    sim.cursor = None;
    sim.rebuild(same);
}
/// A run that ended without a result left its reason in the notice; the log keeps it and says what to do.
fn failed(s: &mut AppState) {
    s.sim.waiting = false;
    let Some(text) = s.notice.take() else { return };
    let mut log = log::explain(&text);
    let short = text.lines().next().unwrap_or_default().to_string();
    if !log.iter().any(|e| e.error) {
        log.insert(
            0,
            log::Entry {
                error: true,
                text: short.clone(),
            },
        );
    }
    s.notice = Some(if text.contains('\n') {
        "The simulation failed. The log says what to do.".into()
    } else {
        short
    });
    (s.sim.log, s.sim.raw, s.sim.failure) = (log, text, true);
}

/// What a search found, in words.
fn answer(v: &Value) -> Option<String> {
    let a: cc_spice::study::Answer = serde_json::from_value(v["seek"].clone()).ok()?;
    let runs = v["runs"].as_array().into_iter().flatten();
    let label = |r: &Value| r["at"].as_f64() == a.at;
    let label = runs
        .into_iter()
        .find(|r| label(r))
        .and_then(|r| r["label"].as_str());
    let value = si(a.value.unwrap_or(f64::NAN), &a.unit);
    Some(match (a.problem, label) {
        (None, Some(l)) => {
            let more = match a.others.len() {
                0 => "",
                _ => {
                    " Other values in this range give it too: see where the curve passes it again."
                }
            };
            let note = a.note.map_or(String::new(), |n| format!(" {n}."));
            format!("{l} gives {value}.{more}{note}")
        }
        (Some(e), Some(l)) => format!("Not found. {e}. The closest is {l} with {value}."),
        (e, None) => format!("Not found. {}.", e.unwrap_or_default()),
    })
}

pub fn tabs(s: &AppState) -> Vec<Tab> {
    let button = |id: &str, label: &str, icon: &str, enabled: bool, active: bool| Button {
        id: id.into(),
        label: label.into(),
        icon: icon.into(),
        enabled,
        active,
    };
    let sim = &s.sim;
    let curves = sim.kind().is_some_and(|k| k != Kind::Op);
    let ac = matches!(sim.kind(), Some(Kind::Ac | Kind::Spectrum));
    let section = |title: &str, buttons| Section {
        title: title.into(),
        buttons,
    };
    vec![Tab {
        title: "Simulate".into(),
        sections: vec![
            section(
                "Run",
                vec![button("sim.run", "Run", "run", s.work.is_none(), false)],
            ),
            section(
                "Plots",
                vec![
                    button(
                        "sim.fit",
                        "Fit",
                        "fit",
                        curves && sim.axis.view.is_some(),
                        false,
                    ),
                    button("sim.decibel", "Decibels", "plot", ac, !sim.linear),
                    button(
                        "sim.reference",
                        "Keep as reference",
                        "copy",
                        curves,
                        sim.reference.is_some(),
                    ),
                    button("sim.picture", "Copy picture", "export", curves, false),
                ],
            ),
            section(
                "View",
                vec![button(
                    "sim.schematic",
                    "Schematic",
                    "schematic",
                    true,
                    sim.strip_open,
                )],
            ),
        ],
    }]
}

pub fn action(s: &mut AppState, id: &str) -> bool {
    follow(s);
    let sim = &mut s.sim;
    match id {
        "sim.run" => run(s),
        "sim.fit" => sim.axis.view = None,
        "sim.decibel" => {
            sim.linear = !sim.linear;
            sim.rebuild(true);
        }
        "sim.reference" => {
            sim.reference = match (&sim.reference, &sim.data) {
                (None, Some(d)) => Some((d.clone(), sim.signals.clone())),
                _ => None,
            }
        }
        "sim.picture" => sim.view.shoot = true,
        "sim.schematic" => sim.strip_open = !sim.strip_open,
        _ => match KINDS.iter().position(|k| k.0 == id) {
            Some(kind) => sim.form.kind = kind,
            None => return false,
        },
    }
    true
}

/// A 24 pt icon button with a name for screen readers.
fn icon_button(ui: &mut Ui, icon: &str, tip: &str, active: bool) -> bool {
    let t = Tokens::get(ui.ctx());
    let (rect, r) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, tip));
    if r.hovered() {
        ui.painter().rect_filled(rect, Tokens::RADIUS, t.hover);
    }
    if r.has_focus() {
        let edge = Stroke::new(1.5, t.accent);
        ui.painter()
            .rect_stroke(rect, Tokens::RADIUS, edge, egui::StrokeKind::Inside);
    }
    let ink = match () {
        _ if active => t.accent,
        _ if r.hovered() => t.text,
        _ => t.text_dim,
    };
    let at = Rect::from_center_size(rect.center(), vec2(14.0, 14.0));
    cc_look::icons::paint(ui, at, icon, ink);
    let clicked = r.clicked();
    r.on_hover_text(tip);
    clicked
}

pub fn show(ui: &mut Ui, s: &mut AppState) {
    if s.sim.waiting && s.work.is_none() {
        failed(s);
    }
    let typing = ui.ctx().text_edit_focused();
    let key = |k| !typing && ui.input(|i| i.key_pressed(k));
    if key(egui::Key::Space) && s.sim.strip_open && ui.memory(|m| m.focused().is_none()) {
        s.sim.strip.playing = !s.sim.strip.playing;
    }
    if s.sim.waiting
        && let Some(w) = &mut s.work
    {
        let [done, all] = [0, 1].map(|i| s.sim.progress[i].load(Relaxed));
        if all > 0 {
            w.label = format!("Simulating, {done} of {all} runs…");
        }
    }
    if key(egui::Key::Escape) {
        s.sim.axis.cursors = [None; 2];
    }
    follow(s);
    let stale = s.sim.data.is_some() && s.sim.revision != s.session.revision();
    let project = s.session.project().clone();
    status(ui, s, &project, stale);
    dock::left(ui, "sim_left", |ui| signals(ui, &mut s.sim));
    dock::right(ui, "sim_right", |ui| {
        dock::tabs(ui, &["Setup", "Results"], &mut s.sim.side);
        egui::ScrollArea::vertical().show(ui, |ui| {
            if s.sim.side == 0 {
                form::show(ui, &mut s.sim, &project);
                source::show(ui, s, &project);
                return;
            }
            if s.sim.kind().is_none_or(|k| k == Kind::Op) {
                dock::empty(
                    ui,
                    "Cursors and measurements of the curves appear here.",
                    None,
                );
            }
            saved::noise(ui, &s.sim);
            view::setup(ui, &mut s.sim);
            cursors(ui, &mut s.sim);
            measurements(ui, &mut s.sim);
            saved::show(ui, s, &project);
            if !stale {
                power::show(ui, &mut s.sim, &project);
            }
            export(ui, s, &project.name);
        });
    });
    if !ui.ctx().text_edit_focused() {
        keep(s);
    }
    dock::stage(ui, |ui| {
        let full = ui.available_rect_before_wrap();
        if s.sim.strip_open {
            let t = Tokens::get(ui.ctx());
            egui::Panel::top("sim_strip")
                .resizable(true)
                .default_size(full.height() * 0.36)
                .size_range(120.0..=(full.height() - 160.0).max(121.0))
                .frame(egui::Frame::NONE.fill(t.canvas))
                .show(ui, |ui| schematic(ui, s, &project, !stale));
        }
        if stale {
            banner(ui, s.work.is_some());
        }
        if s.sim.family.is_some() {
            let t = Tokens::get(ui.ctx());
            egui::Panel::bottom("sim_family")
                .resizable(true)
                .default_size(216.0)
                .size_range(110.0..=(full.height() * 0.6).max(111.0))
                .frame(egui::Frame::NONE.fill(t.panel))
                .show(ui, |ui| family::show(ui, &mut s.sim));
        }
        s.sim.view.area = Some(ui.available_rect_before_wrap());
        centre(ui, s, stale);
        view::copy(ui, &mut s.sim);
    });
    s.sim.cursor = s.sim.axis.cursors[0];
}

fn schematic(ui: &mut Ui, s: &mut AppState, project: &std::sync::Arc<Project>, live: bool) {
    let sim = &mut s.sim;
    let kind = sim.kind().filter(|_| live);
    if !live {
        sim.strip.playing = false;
    }
    if let (Some(kind @ (Kind::Time | Kind::Dc)), Some(range)) = (kind, sim.range()) {
        let t = Tokens::get(ui.ctx());
        egui::Panel::bottom("sim_player")
            .exact_size(32.0)
            .resizable(false)
            .frame(
                egui::Frame::NONE
                    .fill(t.panel)
                    .inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| strip::player(ui, sim, range, kind.unit()));
            });
    } else {
        sim.strip.playing = false;
    }
    if let Some(strip::Probe::Toggle(name)) = strip::show(ui, project, sim, live) {
        if sim.signal(&name).is_some() {
            sim.toggle(&name);
        } else {
            s.notice = Some(if sim.data.is_some() {
                format!("{name} is not in the results. Run the simulation again.")
            } else {
                "There are no results yet. Run the simulation first.".into()
            });
        }
    }
}

fn banner(ui: &mut Ui, busy: bool) {
    let t = Tokens::get(ui.ctx());
    egui::Panel::top("sim_stale")
        .exact_size(28.0)
        .resizable(false)
        .frame(
            egui::Frame::NONE
                .fill(t.panel)
                .inner_margin(egui::Margin::symmetric(12, 0)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let text = if busy {
                    "Out of date: the new run is not finished yet."
                } else {
                    "Out of date: the project changed after this run. Press Run (F5) to update."
                };
                ui.colored_label(t.warning, text);
            });
        });
}

fn status(ui: &mut Ui, s: &mut AppState, p: &Arc<Project>, stale: bool) {
    let sim = &mut s.sim;
    let mut items = Vec::new();
    let mut item = |id: &str, text: String, tone| {
        items.push(Status {
            id: id.into(),
            text,
            tone,
        });
    };
    if s.work.is_some() && sim.waiting {
        item("", "Simulating".into(), Tone::Busy);
    } else if sim.failure {
        item("", "The last run failed".into(), Tone::Error);
    } else if stale {
        item("sim.run", "Out of date, click to run".into(), Tone::Warning);
    }
    let notes = sim.log.iter().filter(|e| !e.error).count();
    if notes > 0 && !sim.failure {
        let s = if notes == 1 { "" } else { "s" };
        item("", format!("{notes} note{s} in the log"), Tone::Warning);
    }
    if let Some(d) = sim.data.as_ref().filter(|d| d.x.len() > 1) {
        item("", format!("{} points", d.x.len()), Tone::Plain);
    }
    let sheets: Vec<_> = if sim.strip_open {
        let p = sim.strip.flat(p);
        p.sheets.values().map(|q| (q.name.clone(), None)).collect()
    } else {
        Vec::new()
    };
    let hit = shell::status_bar(ui, &sheets, &mut sim.strip.sheet, &items);
    if hit.as_deref() == Some("sim.run") {
        run(s);
    }
}

fn message(ui: &Ui, rect: Rect, text: &str, color: Color32) {
    let error = color == Tokens::get(ui.ctx()).error;
    let (icon, ink) = if error {
        ("error", color)
    } else {
        ("plot", Tokens::get(ui.ctx()).accent)
    };
    dock::placeholder(ui, rect, icon, text, ink);
}

fn centre(ui: &mut Ui, s: &mut AppState, stale: bool) {
    let t = Tokens::get(ui.ctx());
    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, 0.0, t.canvas);
    let empty = s
        .session
        .project()
        .sheets
        .values()
        .all(|x| x.symbols.is_empty());
    let sim = &mut s.sim;
    let Some(kind) = sim.kind() else {
        let (text, color) = match sim.log.iter().find(|e| e.error) {
            Some(e) if sim.failure => (e.text.clone(), t.error),
            _ if s.work.is_some() => ("Simulating…".into(), t.text_dim),
            _ if empty => (
                "Nothing to simulate yet. Draw a circuit in the schematic first.".into(),
                t.text_dim,
            ),
            _ => (
                "No results yet. Choose an analysis on the right and press Run (F5).".into(),
                t.text_dim,
            ),
        };
        message(ui, rect, &text, color);
        return;
    };
    if let Some(f) = sim.family.as_ref().filter(|f| f.random && !f.has_curves()) {
        let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink(12.0)));
        family::histogram(&mut child, f);
        return;
    }
    if kind == Kind::Op && sim.family.is_some() {
        let text = "What was compared has no order, so there is no curve. The table below has the numbers.";
        message(ui, rect, text, t.text_dim);
        return;
    }
    let silent = sim.log.iter().find(|e| e.text == NO_AC);
    if kind == Kind::Op {
        operating_point(ui, sim, stale);
    } else if let Some(e) = silent.filter(|_| kind == Kind::Ac) {
        message(ui, rect, &e.text, t.warning);
    } else if sim.panes.is_empty() {
        let text =
            "All signals are hidden. Turn one on in the list, or click a wire in the schematic.";
        message(ui, rect, text, t.text_dim);
    } else if !view::show(ui, sim, rect) {
        plots(ui, sim, kind, rect);
    }
}

fn plots(ui: &mut Ui, sim: &mut Sim, kind: Kind, rect: Rect) {
    let (t, eda) = (Tokens::get(ui.ctx()), EdaTokens::get(ui.ctx()));
    let mut axis = std::mem::take(&mut sim.axis);
    axis.begin();
    let n = sim.panes.len();
    let room = rect.height() - SPLIT * (n - 1) as f32;
    let need = PLOT_MIN * n as f32;
    let scroll = room < need;
    let room = room.max(need);
    let total: f32 = sim.panes.iter().map(|p| p.weight).sum();
    let mut events = Vec::new();
    let mut resize = None;
    let mut body = |ui: &mut Ui| {
        let Some(d) = &sim.data else { return };
        let origin = ui.cursor().min;
        let width = rect.width();
        ui.allocate_exact_size(vec2(width, room + SPLIT * (n - 1) as f32), Sense::hover());
        let mut y = origin.y;
        for (i, pane) in sim.panes.iter().enumerate() {
            let height = room * pane.weight / total;
            let r = Rect::from_min_size(pos2(origin.x, y), vec2(width, height));
            let mut traces = Vec::new();
            if let Some((d, old)) = &sim.reference {
                for q in old.iter().filter(|q| pane.names.contains(&q.name)) {
                    traces.push(plot::Trace {
                        name: &q.name,
                        x: &d.x,
                        y: q.y(d),
                        unit: &q.unit,
                        color: sim.colors.get(&q.base, &eda),
                        faded: true,
                    });
                }
                // A reference from another kind of analysis has another axis.
                if Kind::of(d) != kind {
                    traces.clear();
                }
            }
            if let Some(f) = &sim.family {
                // Many lines over each other stay a cloud that the chosen one stands out of.
                let fade = (30.0 / f.runs.len() as f32).clamp(0.35, 1.0);
                for (k, r) in f.runs.iter().enumerate() {
                    let Some(d) = r.data.as_ref().filter(|_| k != f.run) else {
                        continue;
                    };
                    for q in r.signals.iter().filter(|q| pane.names.contains(&q.name)) {
                        traces.push(plot::Trace {
                            name: &q.name,
                            x: &d.x,
                            y: q.y(d),
                            unit: &q.unit,
                            color: sim.colors.get(&q.base, &eda).gamma_multiply(fade),
                            faded: true,
                        });
                    }
                }
            }
            let names = pane.names.iter().filter_map(|n| sim.signal(n));
            traces.extend(names.map(|q| plot::Trace {
                name: &q.name,
                x: &d.x,
                y: q.y(d),
                unit: &q.unit,
                color: sim.colors.get(&q.base, &eda),
                faded: false,
            }));
            let look = plot::Plot {
                traces: &traces,
                x_unit: kind.unit(),
                log_x: form::log_x(sim, kind),
                x_labels: i + 1 == n,
                marker: sim.strip.at.filter(|_| sim.strip_open),
                selected: sim.selected.as_deref(),
            };
            let mut child = ui.new_child(UiBuilder::new().id_salt(("plot", i)).max_rect(r));
            match plot::show(&mut child, &look, &mut axis) {
                Some(plot::Event::Close) => events.push((i, None)),
                Some(plot::Event::Select(k)) => {
                    events.push((i, traces.get(k).map(|t| t.name.to_string())));
                }
                None => {}
            }
            y += height;
            if i + 1 < n {
                let bar = Rect::from_min_size(pos2(origin.x, y), vec2(width, SPLIT));
                let h = ui.interact(bar, ui.scope_id().with(("split", i)), Sense::drag());
                let on = h.hovered() || h.dragged();
                let stroke = Stroke::new(1.0, if on { t.accent } else { t.border });
                ui.painter().hline(bar.x_range(), bar.center().y, stroke);
                if on {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                }
                if h.dragged() {
                    resize = Some((i, h.drag_delta().y));
                }
                y += SPLIT;
            }
        }
    };
    if scroll {
        egui::ScrollArea::vertical()
            .id_salt("plots")
            // The wheel belongs to the plots; the bar and a touchpad drag on it scroll.
            .scroll_source(egui::scroll_area::ScrollSource::SCROLL_BAR)
            .show(ui, body);
    } else {
        body(ui);
    }
    sim.axis = axis;
    if let Some((i, dy)) = resize {
        let least = PLOT_MIN / room * total;
        let d = dy / room * total;
        let (a, b) = (sim.panes[i].weight, sim.panes[i + 1].weight);
        let d = d.clamp((least - a).min(0.0), (b - least).max(0.0));
        sim.panes[i].weight = a + d;
        sim.panes[i + 1].weight = b - d;
    }
    for (i, e) in events {
        match e {
            Some(name) => sim.selected = Some(name),
            None => {
                sim.panes.remove(i);
                sim.recolor();
            }
        }
    }
}

/// An operating point has no axis, so its values are a table.
fn operating_point(ui: &mut Ui, sim: &Sim, stale: bool) {
    let Some(d) = &sim.data else { return };
    let t = Tokens::get(ui.ctx());
    let ink = if stale { t.text_dim } else { t.text };
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.add_space(8.0);
        for (group, title) in Group::ALL {
            let rows: Vec<_> = matching(sim, group).collect();
            if rows.is_empty() {
                continue;
            }
            let width = ui.available_width().min(520.0);
            let line = |ui: &mut Ui, text: &str, value: &str, ink, font: FontId| {
                let (r, _) = ui.allocate_exact_size(vec2(width, Tokens::ROW), Sense::hover());
                let p = ui.painter();
                let left = pos2(r.left() + 20.0, r.center().y);
                p.text(left, Align2::LEFT_CENTER, text, font, ink);
                let right = pos2(r.right(), r.center().y);
                let mono = FontId::monospace(Tokens::BODY);
                p.text(right, Align2::RIGHT_CENTER, value, mono, ink);
                let edge = Stroke::new(1.0, t.grid);
                p.hline(r.left() + 20.0..=r.right(), r.bottom(), edge);
            };
            ui.spacing_mut().item_spacing.y = 0.0;
            let head = cc_look::fonts::semibold(ui.ctx(), Tokens::BODY);
            line(ui, title, "", t.text, head);
            for q in rows {
                let v = q.y(d).first().copied().unwrap_or(f64::NAN);
                let mono = FontId::monospace(Tokens::BODY);
                line(ui, &q.name, &si(v, &q.unit), ink, mono);
            }
            ui.add_space(12.0);
        }
        if !d.figures.is_empty() {
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(20, 4))
                .show(ui, |ui| {
                    ui.set_max_width(500.0);
                    ui.add_space(8.0);
                    for (name, f) in &d.figures {
                        let label = name.replace('_', " ");
                        value_row(ui, &label, &si(f.value, &f.unit), "");
                    }
                });
        }
    });
}

fn matching(sim: &Sim, group: Group) -> impl Iterator<Item = &Signal> {
    let want = sim.filter.trim().to_lowercase();
    let found = move |s: &&Signal| s.group == group && s.name.to_lowercase().contains(&want);
    sim.signals.iter().filter(found)
}

enum RowEvent {
    Toggle,
    NewPlot,
    Select,
    Remove,
}
/// Color, name and value of a signal; the buttons appear when the row is used.
fn signal_row(
    ui: &mut Ui,
    q: &Signal,
    value: &str,
    color: Option<Color32>,
    selected: bool,
) -> Option<RowEvent> {
    let t = Tokens::get(ui.ctx());
    let size = vec2(ui.available_width(), Tokens::ROW);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let id = ui.scope_id().with(("signal", &q.name));
    let r = ui.interact(rect, id, Sense::click());
    r.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::ListItem, true, color.is_some(), &q.name)
    });
    let inside = ui.rect_contains_pointer(rect);
    let back = rect.shrink2(vec2(4.0, 0.0));
    if selected {
        ui.painter()
            .rect_filled(back, Tokens::RADIUS, t.accent_soft);
    } else if inside {
        ui.painter().rect_filled(back, Tokens::RADIUS, t.hover);
    }
    if r.has_focus() {
        let edge = Stroke::new(1.5, t.accent);
        ui.painter()
            .rect_stroke(back, Tokens::RADIUS, edge, egui::StrokeKind::Inside);
    }
    let y = rect.center().y;
    let swatch = Rect::from_center_size(pos2(rect.left() + 18.0, y), vec2(10.0, 10.0));
    match color {
        Some(c) => ui.painter().rect_filled(swatch, 2.0, c),
        None => ui.painter().rect_stroke(
            swatch,
            2.0,
            Stroke::new(1.0, t.control_border),
            egui::StrokeKind::Inside,
        ),
    };
    let mut event = None;
    let mut right = rect.right() - 12.0;
    let mut button = |ui: &mut Ui, icon: &str, tip: &str, what| {
        let cell = Rect::from_center_size(pos2(right - 7.0, y), vec2(18.0, 20.0));
        let b = ui
            .interact(cell, id.with(icon), Sense::click())
            .on_hover_text(tip);
        b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
        let ink = if b.hovered() || b.has_focus() {
            t.text
        } else {
            t.text_dim
        };
        let at = Rect::from_center_size(cell.center(), vec2(14.0, 14.0));
        cc_look::icons::paint(ui, at, icon, ink);
        if b.clicked() {
            event = Some(what);
        }
        right -= 21.0;
    };
    if inside || r.has_focus() {
        if color.is_some() {
            button(ui, "eye", "Hide", RowEvent::Toggle);
        } else {
            button(ui, "eye_off", "Show", RowEvent::Toggle);
        }
        button(ui, "plot", "Add to a new plot", RowEvent::NewPlot);
        if q.group == Group::Calculated && q.name == q.base {
            button(ui, "delete", "Delete this trace", RowEvent::Remove);
        }
    } else {
        let font = FontId::monospace(Tokens::SMALL);
        let at = pos2(right, y);
        let used = ui
            .painter()
            .text(at, Align2::RIGHT_CENTER, value, font, t.text_dim);
        right = used.left() - 6.0;
    }
    let left = rect.left() + 30.0;
    let ink = if color.is_some() { t.text } else { t.text_dim };
    let font = FontId::monospace(Tokens::BODY);
    let mut job = egui::text::LayoutJob::simple_singleline(q.name.clone(), font, ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - left).max(10.0));
    let galley = ui.painter().layout_job(job);
    let cut = galley.elided;
    let at = pos2(left, y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, ink);
    let r = if cut { r.on_hover_text(&q.name) } else { r };
    r.context_menu(|ui| {
        Tokens::menu(ui);
        ui.set_min_width(200.0);
        let show = if color.is_some() { "Hide" } else { "Show" };
        if ui.button(show).clicked() {
            event = Some(RowEvent::Toggle);
            ui.close();
        }
        if ui.button("Add to a new plot").clicked() {
            event = Some(RowEvent::NewPlot);
            ui.close();
        }
    });
    if event.is_none() && r.clicked() {
        // A hidden signal has nothing to select yet, so a click shows it.
        event = Some(if color.is_some() {
            RowEvent::Select
        } else {
            RowEvent::Toggle
        });
    }
    event
}

fn signals(ui: &mut Ui, sim: &mut Sim) {
    let eda = EdaTokens::get(ui.ctx());
    let count = sim.signals.len();
    dock::title(ui, "Signals", (count > 0).then_some(count));
    if count > 0 {
        dock::filter(ui, "Filter signals", &mut sim.filter);
    }
    let mut event = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if count == 0 {
                dock::empty(ui, "The signals of a run are listed here.", None);
            }
            let at = sim.axis.hover.or(sim.axis.cursors[0]);
            for (group, title) in Group::ALL {
                let rows: Vec<&Signal> = matching(sim, group).collect();
                if rows.is_empty() {
                    continue;
                }
                dock::list_section(ui, title, |ui| {
                    for q in rows {
                        let value = sim.data.as_ref().and_then(|d| match at {
                            _ if d.x.len() < 2 => q.y(d).first().copied(),
                            Some(x) => plot::sample(&d.x, q.y(d), x),
                            None => None,
                        });
                        let value = value.map_or(String::new(), |v| si(v, &q.unit));
                        let on = sim.shown(&q.name);
                        let color = on.then(|| sim.colors.get(&q.base, &eda));
                        let selected = on && sim.selected.as_ref() == Some(&q.name);
                        if let Some(e) = signal_row(ui, q, &value, color, selected) {
                            event = Some((q.name.clone(), e));
                        }
                    }
                });
            }
            if count > 0
                && Group::ALL
                    .iter()
                    .all(|g| matching(sim, g.0).next().is_none())
            {
                dock::empty(ui, "No signal matches the filter.", None);
            }
            if sim.data.is_some() {
                dock::section(ui, "Add a calculated trace", |ui| {
                    let hint = "v(out)-v(in)";
                    if expression_field(ui, hint, &mut sim.draft) {
                        event = Some((String::new(), RowEvent::NewPlot));
                    }
                    if let Some(p) = &sim.problem {
                        dock::note(ui, Tone::Error, p);
                    }
                    for (text, why) in &sim.failed {
                        dock::note(ui, Tone::Warning, &format!("{text}: {why}"));
                    }
                });
            }
            messages(ui, sim);
        });
    match event {
        Some((name, RowEvent::NewPlot)) if name.is_empty() => sim.add_expression(),
        Some((name, RowEvent::Toggle)) => sim.toggle(&name),
        Some((name, RowEvent::NewPlot)) => sim.new_plot(&name),
        Some((name, RowEvent::Select)) => sim.selected = Some(name),
        Some((name, RowEvent::Remove)) => sim.remove_expression(&name),
        None => {}
    }
}
/// `true` when Enter was pressed in it.
fn expression_field(ui: &mut Ui, hint: &str, text: &mut String) -> bool {
    let r = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .font(egui::TextStyle::Monospace)
            .desired_width(f32::INFINITY),
    );
    let r = r.on_hover_text(
        "Functions: db abs ph re im sqrt exp ln log10. Press Enter to add, for example db(v(out)/v(in)).",
    );
    r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !text.trim().is_empty()
}

fn messages(ui: &mut Ui, sim: &Sim) {
    let raw = sim.failure && !sim.raw.trim().is_empty();
    if sim.log.is_empty() && !raw {
        return;
    }
    dock::section(ui, "Simulation log", |ui| {
        for e in &sim.log {
            let tone = if e.error { Tone::Error } else { Tone::Warning };
            dock::note(ui, tone, &e.text);
        }
        if raw {
            egui::CollapsingHeader::new("ngspice output")
                .default_open(sim.log.is_empty())
                .show(ui, |ui| {
                    let text = egui::RichText::new(&sim.raw)
                        .monospace()
                        .size(Tokens::SMALL);
                    ui.add(egui::Label::new(text).wrap().selectable(true));
                });
        }
    });
}

/// A label and a number in the monospace face, with a tooltip that explains the label.
fn value_row(ui: &mut Ui, label: &str, value: &str, tip: &str) {
    let t = Tokens::get(ui.ctx());
    let size = vec2(ui.available_width(), 20.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::hover());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{label}: {value}"))
    });
    let p = ui.painter();
    let font = FontId::proportional(Tokens::BODY);
    p.text(
        r.left_center(),
        Align2::LEFT_CENTER,
        label,
        font,
        t.text_dim,
    );
    let mono = FontId::monospace(Tokens::BODY);
    p.text(r.right_center(), Align2::RIGHT_CENTER, value, mono, t.text);
    if !tip.is_empty() {
        resp.on_hover_text(tip);
    }
}

fn cursors(ui: &mut Ui, sim: &mut Sim) {
    let Some(kind) = sim.kind().filter(|k| *k != Kind::Op) else {
        return;
    };
    let mut clear = false;
    dock::section(ui, "Cursors", |ui| {
        let [a, b] = sim.axis.cursors;
        if a.is_none() && b.is_none() {
            let t = Tokens::get(ui.ctx());
            let text = "Click a plot to set cursor A, Shift+click to set cursor B.";
            ui.add(egui::Label::new(egui::RichText::new(text).color(t.text_dim)).wrap());
            return;
        }
        let x = kind.unit();
        let q = sim.selected.as_ref().and_then(|n| sim.signal(n));
        let y = |c: Option<f64>| {
            let (q, d) = (q?, sim.data.as_ref()?);
            plot::sample(&d.x, q.y(d), c?).filter(|v| v.is_finite())
        };
        let unit = q.map_or("", |q| q.unit.as_str());
        for (name, c) in [("A", a), ("B", b)] {
            if let Some(c) = c {
                value_row(ui, &format!("{name} position"), &si(c, x), "");
            }
        }
        if let (Some(a), Some(b)) = (a, b) {
            value_row(ui, "Difference (dx)", &si(b - a, x), "");
            if kind == Kind::Time && a != b {
                value_row(ui, "1/dx", &si(1.0 / (b - a).abs(), "Hz"), "");
            }
        }
        if let Some(q) = q {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(&q.name).monospace());
        }
        for (name, c) in [("A", a), ("B", b)] {
            if let Some(v) = y(c) {
                let label = if kind == Kind::Ac && unit == "dB" {
                    format!("Gain at {name}")
                } else {
                    format!("Value at {name}")
                };
                value_row(ui, &label, &si(v, unit), "");
            }
        }
        if let (Some(a), Some(b), Some(ya), Some(yb)) = (a, b, y(a), y(b)) {
            value_row(ui, "Difference (dy)", &si(yb - ya, unit), "");
            if a != b {
                let slope = (yb - ya) / (b - a);
                let per = if x.is_empty() { "" } else { "/" };
                value_row(ui, "Slope", &si(slope, &format!("{unit}{per}{x}")), "dy/dx");
            }
        }
        ui.add_space(4.0);
        clear = forms::push_button(ui, "Clear cursors", false);
    });
    if clear {
        sim.axis.cursors = [None; 2];
    }
}

fn measure(sim: &Sim, name: &str, range: (f64, f64)) -> Measured {
    let mut rows = Vec::new();
    let mut row = |label, value: Option<f64>, unit: &str, tip| {
        rows.extend(value.map(|v| (label, si(v, unit), tip)));
    };
    if let (Some(d), Some(q)) = (&sim.data, sim.signal(name)) {
        let (kind, y, unit) = (Kind::of(d), q.y(d), q.unit.as_str());
        if kind == Kind::Ac && unit == "dB" {
            let phase = sim.signal(&data::phase_name(&q.base));
            let phase = phase.map_or(&[][..], |p| p.y(d));
            if let Some(r) = measure::response(&d.x, y, phase, range) {
                let doubt = r.doubt.unwrap_or_default();
                row("Highest gain", Some(r.peak), "dB", doubt);
                row("Peak at", Some(r.peak_at), "Hz", doubt);
                let tip = "3 dB below the highest gain in the visible range";
                let tip = r.doubt.unwrap_or(tip);
                row("-3 dB, lower", r.low, "Hz", tip);
                row("-3 dB, upper", r.high, "Hz", tip);
                let tip = "How far the gain is below 0 dB where the phase passes -180°. It has a meaning only for a loop gain.";
                row("Gain margin", r.gain_margin.map(|m| m.0), "dB", tip);
                let tip = "180° plus the phase where the gain falls to 0 dB. It has a meaning only if this trace is a loop gain.";
                row("Phase margin", r.margin.map(|m| m.0), "°", tip);
                row("Unity gain at", r.margin.map(|m| m.1), "Hz", tip);
            }
        } else if let Some(m) = measure::time(&d.x, y, range) {
            if let Some(raw) = d.vectors.get(&q.base).filter(|_| kind == Kind::Spectrum)
                && let Ok(found) = measure::distortion(&d.x, raw, None, &d.window)
            {
                row(
                    "Fundamental",
                    Some(found.base),
                    "Hz",
                    "The strongest frequency",
                );
                let tip = "Harmonics 2 to 10 against the fundamental (THD)";
                let tip = found.note.unwrap_or(tip);
                row("Distortion", Some(found.percent), "%", tip);
            }
            row("Minimum", Some(m.min), unit, "");
            row("Maximum", Some(m.max), unit, "");
            row("Peak to peak", Some(m.max - m.min), unit, "");
            if matches!(kind, Kind::Time | Kind::Dc) {
                row("Mean", Some(m.mean), unit, "Weighted by time");
                row("RMS", Some(m.rms), unit, "Weighted by time");
            }
            if kind == Kind::Time {
                row("Frequency", m.period.map(|p| 1.0 / p), "Hz", "");
                row("Period", m.period, "s", "");
                row(
                    "Rise time",
                    m.rise,
                    "s",
                    "10 % to 90 % of the first rising edge",
                );
                row(
                    "Fall time",
                    m.fall,
                    "s",
                    "90 % to 10 % of the first falling edge",
                );
                let tip = "Above the level the signal settles at, in percent of the step";
                row("Overshoot", m.overshoot, "%", tip);
            }
        }
    }
    Measured {
        key: (name.into(), range, sim.runs),
        rows,
    }
}
fn measurements(ui: &mut Ui, sim: &mut Sim) {
    let (Some(name), Some(range)) = (sim.selected.clone(), sim.range()) else {
        return;
    };
    if sim.kind() == Some(Kind::Op) {
        return;
    }
    let key = (name, range, sim.runs);
    if sim.measured.as_ref().is_none_or(|m| m.key != key) {
        sim.measured = Some(measure(sim, &key.0, range));
    }
    dock::section(ui, "Measurements", |ui| {
        let part = if sim.axis.view.is_some() {
            "visible range"
        } else {
            "whole run"
        };
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&key.0).monospace());
            let t = Tokens::get(ui.ctx());
            ui.colored_label(t.text_dim, part);
        });
        for (label, value, tip) in sim.measured.iter().flat_map(|m| &m.rows) {
            value_row(ui, label, value, tip);
        }
    });
}

fn export(ui: &mut Ui, s: &mut AppState, project: &str) {
    if s.sim.kind().is_none() {
        return;
    }
    let mut go = false;
    dock::section(ui, "Export", |ui| {
        if s.sim.family.is_none() {
            s.sim.table = 0;
        } else if forms::choice_row(ui, "Data", &TABLES, &mut s.sim.table) {
            s.sim.confirm = None;
        }
        let file = s.sim.csv.get_or_insert_with(|| {
            let name: String = project
                .chars()
                .map(|c| if "/\\:".contains(c) { '-' } else { c })
                .collect();
            format!("~/Documents/CircuitCraft/{name}/simulation.csv")
        });
        if forms::text_row(ui, "CSV file", file) {
            s.sim.confirm = None;
        }
        let again = s.sim.confirm.is_some();
        ui.add_space(4.0);
        go = forms::push_button(ui, if again { "Overwrite" } else { "Export" }, false);
    });
    if go {
        s.notice = Some(write_csv(&mut s.sim).unwrap_or_else(|e| format!("Nothing exported: {e}")));
    }
}
const TABLES: [&str; 4] = ["Visible curves", "Curves of all runs", "Runs", "Statistics"];
/// Writes the shown signals; an existing file is replaced only by a second click.
fn write_csv(sim: &mut Sim) -> Result<String, String> {
    let text = sim.csv.clone().unwrap_or_default();
    let text = text.trim();
    let path = match text.strip_prefix("~/") {
        Some(rest) => crate::prefs::home().ok_or("No home folder")?.join(rest),
        None => PathBuf::from(text),
    };
    if !path.is_absolute() || path.file_name().is_none() {
        return Err("give the full path of the file, such as ~/Documents/run.csv".into());
    }
    if path.exists() && sim.confirm.as_ref() != Some(&path) {
        let e = format!(
            "{} exists already. Click Overwrite to replace it.",
            path.display()
        );
        sim.confirm = Some(path);
        return Err(e);
    }
    let body = match (&sim.family, sim.table) {
        (Some(f), 1) => {
            let shown = sim.panes.iter().flat_map(|p| p.names.iter().cloned());
            f.curves_csv(&shown.collect::<Vec<_>>())?
        }
        (Some(f), 2) => f.runs_csv(),
        (Some(f), 3) => f.statistics_csv(),
        _ => visible_csv(sim)?,
    };
    let write = || {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, &body)
    };
    write().map_err(|e: std::io::Error| e.to_string())?;
    sim.confirm = None;
    Ok(format!(
        "Exported {}: {}",
        cc_look::text::count(body.lines().count().saturating_sub(1), "row"),
        path.display()
    ))
}
fn visible_csv(sim: &Sim) -> Result<String, String> {
    let d = sim.data.as_ref().ok_or("there are no results")?;
    let op = Kind::of(d) == Kind::Op;
    let mut shown: Vec<&Signal> = Vec::new();
    for q in sim.signals.iter().filter(|q| op || sim.shown(&q.name)) {
        shown.push(q);
    }
    if shown.is_empty() {
        return Err("no signal is shown".into());
    }
    let range = sim.range().ok_or("there are no results")?;
    Ok(data::csv(d, &shown, range))
}

#[cfg(test)]
mod tests;
