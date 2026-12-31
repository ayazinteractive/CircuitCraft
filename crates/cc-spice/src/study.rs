//! The same analysis many times: a sweep of one value, or parts within their tolerances.
use crate::{Figure, RunData, Settings, deck_with, expr, measure, wave::Source};
mod seek;
mod vary;
use cc_geom::units;
use cc_model::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

pub use seek::{Answer, Goal, seek};
pub use vary::{compares_models, fits, present};

/// More runs than this take minutes and tell nothing new.
pub const MAX_RUNS: usize = 2000;
/// All points of all curves that are kept.
const POINTS: usize = 400_000;

pub struct Study<'a> {
    pub project: &'a Project,
    pub analysis: &'a Analysis,
    pub settings: Settings,
    pub measure: &'a [Measurement],
    /// Curves to keep: "v(out)" or an expression.
    pub signals: &'a [String],
    pub cancel: &'a Cancel,
    /// Runs done, and all of them.
    pub progress: &'a [AtomicUsize; 2],
}
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Number(f64),
    Text(String),
    /// The name and the card of a model to compare.
    Model(String, String),
}
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Spread {
    /// The tolerance is three standard deviations, and nothing lies outside it.
    #[default]
    Gaussian,
    Uniform,
}
#[derive(Clone, Debug)]
pub struct MonteCarlo {
    pub runs: usize,
    pub seed: u64,
    pub spread: Spread,
    /// Percent for parts without a tolerance of their own, by element: 'R', 'C', 'L', 'V', 'I'.
    pub defaults: BTreeMap<char, f64>,
    /// Also find the worst values, with every part where in its tolerance it makes them worse.
    pub worst: bool,
}
/// Percent; sources are exact unless they say otherwise.
pub const TOLERANCES: [(char, f64); 3] = [('R', 1.0), ('C', 10.0), ('L', 20.0)];

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Run {
    pub label: String,
    /// The swept number.
    pub at: Option<f64>,
    pub error: Option<String>,
    /// One for each measurement; `None` where the run has no such number.
    pub measures: Vec<Option<f64>>,
    pub x: Vec<f64>,
    pub vectors: BTreeMap<String, Vec<f64>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub phase: BTreeMap<String, Vec<f64>>,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Worst {
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// How much each part at the top of its tolerance changes the number, the largest first.
    pub parts: Vec<(String, f64)>,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Histogram {
    pub from: f64,
    pub to: f64,
    pub counts: Vec<usize>,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Summary {
    pub name: String,
    pub unit: String,
    /// Runs that have the number.
    pub count: usize,
    pub nominal: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub mean: Option<f64>,
    pub sigma: Option<f64>,
    /// The runs of the smallest and the largest value.
    pub min_run: Option<String>,
    pub max_run: Option<String>,
    pub histogram: Option<Histogram>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worst: Option<Worst>,
    /// Why some runs have no number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Grid {
    pub columns: Side,
    pub rows: Side,
}
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Side {
    /// What is varied.
    pub name: String,
    pub labels: Vec<String>,
    /// The number of each, where it is one.
    pub at: Vec<Option<f64>>,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    pub axis: String,
    /// Of a sweep over two values: the runs are the rows of this table one after the other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<Grid>,
    pub runs: Vec<Run>,
    pub measurements: Vec<Summary>,
    pub failed: usize,
    /// Tolerance of every part that was varied, in percent.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tolerances: BTreeMap<String, f64>,
    pub notes: Vec<String>,
}

/// What one run changes: the values of parts by designator.
#[derive(Clone, Debug, Default)]
struct Case {
    label: String,
    at: Option<f64>,
    values: BTreeMap<String, String>,
    /// Models of parts by designator.
    cards: BTreeMap<String, String>,
    temperature: Option<f64>,
    /// The parameters of models that change: ngspice leaves out one that it does not know.
    parameters: Vec<String>,
}
/// A run before it is reported: its figures with their units.
struct Got {
    run: Run,
    axis: String,
    figures: Vec<Result<Figure, String>>,
}

/// The element and the value text of a part whose value is a number, as `deck` picks it.
fn value_of<'a>(p: &'a Project, s: &'a Symbol) -> Option<(char, &'a str)> {
    let part = p.parts.get(&s.part)?;
    let model = part.spice.as_ref()?;
    let el = model.element.to_ascii_uppercase();
    if !"RCLVI".contains(el) || model.nodes == ["0"] {
        return None;
    }
    let field = s.fields.get("value").or_else(|| part.fields.get("value"));
    let own = s.spice_override.as_ref();
    // With a model, the value is the name of the model.
    if own.is_none() && model.card.as_deref().is_some_and(|c| !c.trim().is_empty()) {
        return None;
    }
    Some((el, own.or(field)?.trim()))
}
fn symbols(p: &Project) -> impl Iterator<Item = &Symbol> {
    p.sheets.values().flat_map(|s| s.symbols.values())
}
/// The text of a source with another DC value.
fn with_dc(el: char, text: &str, v: f64) -> Result<String, &'static str> {
    let mut s = Source::parse(el, text).ok_or("its value is not a plain source")?;
    if s.wave.is_some() {
        return Err("it has a waveform; give the values as text, such as \"SIN(0 1 1k)\"");
    }
    s.dc = v;
    Ok(s.text())
}

pub fn sweep(s: &Study, what: &str, steps: &[Step]) -> Result<Report, String> {
    sweep_all(s, &[(what.into(), steps.to_vec())])
}
/// Over one value, or over every pair of two.
pub fn sweep_all(s: &Study, over: &[(String, Vec<Step>)]) -> Result<Report, String> {
    let runs: usize = over.iter().map(|o| o.1.len()).product();
    if over.is_empty() || over.len() > 2 || runs == 0 || runs > MAX_RUNS {
        return Err(format!(
            "A sweep needs 1 to {MAX_RUNS} runs, over one or two values; this is {runs}"
        ));
    }
    let (what, steps) = &over[0];
    let columns = vary::cases(s.project, what, steps)?;
    let mut grid = None;
    let cases = match over.get(1) {
        None => columns,
        Some((other, more)) => {
            if other.trim().eq_ignore_ascii_case(what.trim()) {
                return Err(format!("Both values are {what}; vary two different ones"));
            }
            let rows = vary::cases(s.project, other, more)?;
            let side = |name: &str, all: &[Case]| Side {
                name: name.trim().into(),
                labels: all.iter().map(|c| c.label.clone()).collect(),
                at: all.iter().map(|c| c.at).collect(),
            };
            grid = Some(Grid {
                columns: side(what, &columns),
                rows: side(other, &rows),
            });
            let mut all = Vec::new();
            for (row, step) in rows.iter().zip(more) {
                for (c, first) in columns.iter().zip(steps) {
                    all.push(vary::both(s.project, (what, first, c), (other, step, row))?);
                }
            }
            all
        }
    };
    s.progress[1].store(cases.len(), Relaxed);
    let got = run_all(s, &cases, true)?;
    let mut out = report(s, got, None)?;
    out.grid = grid;
    Ok(out)
}

/// The tolerance in percent: the field, a "5%" in the value, or the usual one of its kind.
fn tolerance(y: &Symbol, el: char, text: &str, usual: &BTreeMap<char, f64>) -> Result<f64, String> {
    let percent = |t: &str| {
        let t = t.trim().trim_start_matches(['±', '+', '-', '/']);
        t.trim_end_matches('%')
            .trim()
            .replace(',', ".")
            .parse::<f64>()
    };
    let field = y.fields.get("tolerance").map(|t| t.trim());
    let v = if let Some(t) = field.filter(|t| !t.is_empty()) {
        percent(t).map_err(|_| {
            format!(
                "{}: \"{t}\" is not a tolerance; write it like 1%",
                y.designator
            )
        })?
    } else {
        let own = text.split_whitespace().find(|w| w.ends_with('%'));
        own.and_then(|t| percent(t).ok())
            .or_else(|| usual.get(&el).copied())
            .unwrap_or_default()
    };
    if (0.0..100.0).contains(&v) {
        Ok(v)
    } else {
        Err(format!(
            "{}: a tolerance must be from 0 to below 100 %",
            y.designator
        ))
    }
}

/// A number from 0 to 1 that depends only on its inputs, so one part more does not change the others.
fn random(seed: u64, run: usize, part: &str, draw: u64) -> f64 {
    let mut h = seed ^ 0x9e37_79b9_7f4a_7c15;
    // SplitMix64 after every word.
    let mut mix = |v: u64| {
        h = (h ^ v).wrapping_add(0x9e37_79b9_7f4a_7c15);
        h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        h ^= h >> 31;
        h
    };
    part.bytes().for_each(|b| {
        mix(u64::from(b));
    });
    mix(run as u64);
    (mix(draw) >> 11) as f64 / (1_u64 << 53) as f64
}
/// Where in its tolerance a part is, from -1 to 1.
fn position(spread: Spread, seed: u64, run: usize, part: &str) -> f64 {
    let draw = |i| random(seed, run, part, i);
    match spread {
        Spread::Uniform => draw(0) * 2.0 - 1.0,
        Spread::Gaussian => (0..16)
            .map(|i| {
                let r = (-2.0 * (1.0 - draw(2 * i)).ln()).sqrt();
                r * (std::f64::consts::TAU * draw(2 * i + 1)).cos() / 3.0
            })
            .find(|v| v.abs() <= 1.0)
            .unwrap_or_default(),
    }
}

/// A part that varies.
struct Loose<'a> {
    name: &'a str,
    element: char,
    text: &'a str,
    value: f64,
    percent: f64,
}
impl Loose<'_> {
    fn at(&self, position: f64) -> String {
        let v = self.value * (1.0 + position * self.percent / 100.0);
        if "VI".contains(self.element) {
            with_dc(self.element, self.text, v).unwrap_or_else(|_| self.text.into())
        } else {
            format!("{v:e}")
        }
    }
}
fn loose<'a>(
    p: &'a Project,
    usual: &BTreeMap<char, f64>,
) -> Result<(Vec<Loose<'a>>, Vec<String>), String> {
    let (mut out, mut notes) = (Vec::new(), Vec::new());
    for y in symbols(p) {
        let Some((element, text)) = value_of(p, y) else {
            // A tolerance that somebody wrote down is not left out in silence.
            let asked = y.fields.get("tolerance").map(|t| t.trim());
            let simulated = p.parts.get(&y.part).is_some_and(|q| q.spice.is_some());
            if let Some(t) = asked.filter(|t| simulated && !t.is_empty()) {
                notes.push(format!(
                    "{}: its tolerance {t} is not used, because its value is a model and not a number",
                    y.designator
                ));
            }
            continue;
        };
        let percent = tolerance(y, element, text, usual)?;
        if percent == 0.0 {
            continue;
        }
        let value = if "VI".contains(element) {
            let s = Source::parse(element, text).filter(|s| s.wave.is_none());
            s.map(|s| s.dc)
        } else {
            units::parse_component(element, text).map(|v| v.0)
        };
        match value {
            Some(value) => out.push(Loose {
                name: &y.designator,
                element,
                text,
                value,
                percent,
            }),
            None => notes.push(format!(
                "{}: \"{text}\" is not one number, so it was not varied",
                y.designator
            )),
        }
    }
    out.sort_by_key(|l| l.name);
    out.dedup_by_key(|l| l.name);
    Ok((out, notes))
}

pub fn monte_carlo(s: &Study, m: &MonteCarlo) -> Result<Report, String> {
    let mut usual = BTreeMap::from(TOLERANCES);
    usual.extend(&m.defaults);
    let (parts, notes) = loose(s.project, &usual)?;
    if parts.is_empty() {
        let why =
            "No part has a tolerance; set the field \"tolerance\" of a part, for example to 5%";
        let all: Vec<String> = [why.into()].into_iter().chain(notes).collect();
        return Err(all.join(". "));
    }
    let corners = m.worst && !s.measure.is_empty();
    let all = 1
        + m.runs
        + if corners {
            2 * (parts.len() + s.measure.len())
        } else {
            0
        };
    if m.runs == 0 || all > MAX_RUNS {
        return Err(format!(
            "This needs {all} simulations; use 1 or more runs and at most {MAX_RUNS} simulations in total"
        ));
    }
    s.progress[1].store(all, Relaxed);
    let set = |label: String, at: &dyn Fn(usize) -> f64| Case {
        label,
        values: parts
            .iter()
            .enumerate()
            .map(|(i, l)| (l.name.to_string(), l.at(at(i))))
            .collect(),
        ..Case::default()
    };
    let mut cases = vec![Case {
        label: "nominal".into(),
        ..Case::default()
    }];
    cases.extend((1..=m.runs).map(|run| {
        set(format!("run {run}"), &|i| {
            position(m.spread, m.seed, run, parts[i].name)
        })
    }));
    let got = run_all(s, &cases, true)?;
    let mut unsure = Vec::new();
    let worst = if corners {
        let (worst, notes) = worst_case(s, &parts, &got, &set)?;
        unsure = notes;
        Some(worst)
    } else {
        None
    };
    let mut out = report(s, got, worst)?;
    out.tolerances = parts.iter().map(|l| (l.name.into(), l.percent)).collect();
    out.notes.extend(notes);
    out.notes.extend(unsure);
    Ok(out)
}
type Set<'a> = dyn Fn(String, &dyn Fn(usize) -> f64) -> Case + 'a;
/// Every part alone at both ends of its tolerance gives its direction; then all of them at the bad place together. The
/// worst values are those of all runs, because the bad place of parts together can be another one: that is what the
/// notes say.
fn worst_case(
    s: &Study,
    parts: &[Loose],
    got: &[Got],
    set: &Set,
) -> Result<(Vec<Worst>, Vec<String>), String> {
    let nominal: Vec<Option<f64>> = got
        .first()
        .map(|g| g.run.measures.clone())
        .unwrap_or_default();
    let ends = [-1.0, 1.0];
    let alone: Vec<Case> = (0..parts.len())
        .flat_map(|k| ends.map(|end| (k, end)))
        .map(|(k, end)| set(parts[k].name.into(), &|i| if i == k { end } else { 0.0 }))
        .collect();
    let alone = run_all(s, &alone, false)?;
    // At the bottom and at the top of the tolerance.
    let effect = |m: usize, k: usize| {
        let at = |run: usize| Some(alone[run].run.measures[m]? - nominal[m]?);
        [at(2 * k), at(2 * k + 1)]
    };
    let mut corners = Vec::new();
    for m in 0..s.measure.len() {
        for sign in ends {
            corners.push(set(String::new(), &|i| {
                let [low, high] = effect(m, i).map(|e| e.unwrap_or_default() * sign);
                match () {
                    _ if high > 0.0 && high >= low => 1.0,
                    _ if low > 0.0 => -1.0,
                    // The middle is the bad place.
                    _ => 0.0,
                }
            }));
        }
    }
    let corners = run_all(s, &corners, false)?;
    let mut notes = Vec::new();
    let worst = (0..s.measure.len())
        .map(|m| {
            let mut list: Vec<_> = (0..parts.len())
                .filter_map(|k| Some((parts[k].name.to_string(), effect(m, k)[1]?)))
                .filter(|e| e.1 != 0.0)
                .collect();
            list.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
            list.truncate(10);
            // Both ends on one side of the middle, by more than the solver's last digits.
            let least = 1e-6 * nominal[m].unwrap_or_default().abs();
            let turns = |k: &usize| match effect(m, *k) {
                [Some(a), Some(b)] => a * b > 0.0 && a.abs().min(b.abs()) > least,
                _ => nominal[m].is_some(),
            };
            let odd: Vec<&str> = (0..parts.len())
                .filter(turns)
                .map(|k| parts[k].name)
                .collect();
            if !odd.is_empty() {
                let more = odd.len().saturating_sub(5);
                let more = if more > 0 {
                    format!(" and {more} more")
                } else {
                    String::new()
                };
                notes.push(format!(
                    "{}: the worst case is not certain, it is only the worst of all runs. {}{more} moves the number the \
                     same way at both ends of its tolerance, or leaves none; use more runs to come closer",
                    s.measure[m].name,
                    odd.iter().take(5).copied().collect::<Vec<_>>().join(", "),
                ));
            }
            let all = got.iter().chain(&alone).chain(&corners);
            let all = all.filter_map(|g| g.run.measures[m]);
            let all: Vec<f64> = all.filter(|v| v.is_finite()).collect();
            Worst {
                min: all.iter().copied().min_by(f64::total_cmp),
                max: all.iter().copied().max_by(f64::total_cmp),
                parts: list,
            }
        })
        .collect();
    Ok((worst, notes))
}

/// Every case in its own ngspice, several at a time.
fn run_all(s: &Study, cases: &[Case], curves: bool) -> Result<Vec<Got>, String> {
    let threads = std::thread::available_parallelism().map_or(2, usize::from);
    let threads = (threads / 2).clamp(1, 8).min(cases.len());
    let next = AtomicUsize::new(0);
    let points = POINTS / cases.len().max(1) / s.signals.len().max(1);
    let points = if curves { points.clamp(100, 4000) } else { 0 };
    // The runs that took too much. After three the others are not tried: each would fill the disk again.
    let heavy = AtomicUsize::new(0);
    let work = || {
        let mut out = Vec::new();
        while !s.cancel.is_cancelled() && heavy.load(Relaxed) < 3 {
            let i = next.fetch_add(1, Relaxed);
            let Some(case) = cases.get(i) else { break };
            let got = run_one(s, case, points);
            if too_big(&got).is_some() {
                heavy.fetch_add(1, Relaxed);
            }
            out.push((i, got));
            s.progress[0].fetch_add(1, Relaxed);
        }
        out
    };
    let mut all: Vec<(usize, Got)> = std::thread::scope(|scope| {
        let hands: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        hands
            .into_iter()
            .filter_map(|h| h.join().ok())
            .flatten()
            .collect()
    });
    if s.cancel.is_cancelled() {
        return Err("Simulation cancelled".into());
    }
    if heavy.load(Relaxed) >= 3
        && let Some(why) = all.iter().find_map(|g| too_big(&g.1))
    {
        return Err(why.into());
    }
    if all.len() != cases.len() {
        return Err("A simulation stopped unexpectedly".into());
    }
    all.sort_by_key(|g| g.0);
    Ok(all.into_iter().map(|g| g.1).collect())
}
fn too_big(g: &Got) -> Option<&str> {
    let e = g.run.error.as_deref()?;
    e.starts_with(crate::job::STOPPED).then_some(e)
}
fn run_one(s: &Study, case: &Case, points: usize) -> Got {
    let mut got = Got {
        run: Run {
            label: case.label.clone(),
            at: case.at,
            ..Run::default()
        },
        axis: String::new(),
        figures: Vec::new(),
    };
    match simulate(s, case) {
        Err(e) => {
            got.run.measures = vec![None; s.measure.len()];
            got.run.error = Some(e);
        }
        Ok(d) => {
            got.figures = s.measure.iter().map(|m| measure::evaluate(&d, m)).collect();
            let value = |f: &Result<Figure, String>| f.as_ref().ok().map(|f| f.value);
            got.run.measures = got.figures.iter().map(value).collect();
            if points > 0 && d.x.len() > 1 {
                keep(&mut got.run, &d, s.signals, points);
            }
            got.axis = d.axis;
        }
    }
    got
}
fn simulate(s: &Study, case: &Case) -> Result<RunData, String> {
    let p;
    let project = if case.values.is_empty() && case.cards.is_empty() {
        s.project
    } else {
        p = vary::changed(s.project, case);
        &p
    };
    let set = Settings {
        temperature: case.temperature.or(s.settings.temperature),
        ..s.settings
    };
    let deck = deck_with(project, s.analysis, &set).map_err(|f| {
        let all: Vec<_> = f.into_iter().map(|f| f.message).collect();
        all.join("; ")
    })?;
    let got = crate::run(&deck, s.cancel)?;
    for key in &case.parameters {
        // Every run would be the same one.
        let unknown = format!("unrecognized parameter ({key})");
        if got.log.iter().any(|l| l.to_lowercase().contains(&unknown)) {
            return Err(format!(
                "ngspice has no parameter {} for this kind of model",
                key.to_uppercase()
            ));
        }
    }
    Ok(got)
}
/// Fewer samples, with every peak: the smallest and the largest value of each stretch stay.
fn keep(run: &mut Run, d: &RunData, signals: &[String], points: usize) {
    let mut all = Vec::new();
    for name in signals {
        if let Ok((_, y, phase)) = expr::calculate(d, name) {
            all.push((name.to_lowercase(), y, phase));
        }
    }
    if all.is_empty() {
        // An axis alone would look like curves that are all zero.
        return;
    }
    let n = d.x.len();
    let mut kept: Vec<usize> = (0..n).collect();
    if n > points {
        let size = n.div_ceil((points / 2 / all.len().max(1)).max(1));
        kept = (0..n).step_by(size).chain([n - 1]).collect();
        for (_, y, _) in &all {
            for (k, part) in y.chunks(size).enumerate() {
                let by = |a: &(usize, &f64), b: &(usize, &f64)| a.1.total_cmp(b.1);
                let ends = [
                    part.iter().enumerate().min_by(by),
                    part.iter().enumerate().max_by(by),
                ];
                kept.extend(ends.into_iter().flatten().map(|e| k * size + e.0));
            }
        }
        kept.sort_unstable();
        kept.dedup();
    }
    let pick = |y: &[f64]| kept.iter().map(|i| y[*i]).collect::<Vec<_>>();
    run.x = pick(&d.x);
    for (name, y, phase) in all {
        run.vectors.insert(name.clone(), pick(&y));
        run.phase.extend(phase.map(|p| (name, pick(&p))));
    }
}

fn report(s: &Study, got: Vec<Got>, worst: Option<Vec<Worst>>) -> Result<Report, String> {
    let failed = got.iter().filter(|g| g.run.error.is_some()).count();
    if failed == got.len() {
        let first = got.into_iter().find_map(|g| g.run.error);
        return Err(first.unwrap_or_else(|| "Nothing was simulated".into()));
    }
    // The nominal run is not one of the random ones.
    let nominal = got.first().filter(|g| g.run.label == "nominal").is_some();
    let mut worst = worst.map(Vec::into_iter);
    let mut notes = Vec::new();
    let measurements = s
        .measure
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let figure = |g: &Got| g.figures.get(i).and_then(|f| f.as_ref().ok().cloned());
            let unit = got
                .iter()
                .find_map(figure)
                .map_or(String::new(), |f| f.unit);
            let values: Vec<(f64, &str)> = got[usize::from(nominal)..]
                .iter()
                .filter_map(|g| Some((g.run.measures[i]?, g.run.label.as_str())))
                .filter(|v| v.0.is_finite())
                .collect();
            let n = values.len() as f64;
            let min = values.iter().min_by(|a, b| a.0.total_cmp(&b.0));
            let max = values.iter().max_by(|a, b| a.0.total_cmp(&b.0));
            let mean = (n > 0.0).then(|| values.iter().map(|v| v.0).sum::<f64>() / n);
            let sigma = mean.filter(|_| n > 1.0).map(|m| {
                let square: f64 = values.iter().map(|v| (v.0 - m) * (v.0 - m)).sum();
                (square / (n - 1.0)).sqrt()
            });
            let note = |g: &Got| g.figures.get(i)?.as_ref().ok()?.note.clone();
            notes.extend(
                got.iter()
                    .find_map(note)
                    .map(|n| format!("{}: {n}", m.name)),
            );
            let problem = got
                .iter()
                .find_map(|g| g.figures.get(i)?.as_ref().err().cloned());
            Summary {
                name: m.name.clone(),
                unit,
                count: values.len(),
                nominal: got
                    .first()
                    .filter(|_| nominal)
                    .and_then(|g| g.run.measures[i]),
                min: min.map(|v| v.0),
                max: max.map(|v| v.0),
                mean,
                sigma,
                min_run: min.map(|v| v.1.into()),
                max_run: max.map(|v| v.1.into()),
                histogram: min.zip(max).and_then(|(a, b)| histogram(&values, a.0, b.0)),
                worst: worst.as_mut().and_then(Iterator::next),
                problem,
            }
        })
        .collect();
    Ok(Report {
        axis: got
            .iter()
            .map(|g| &g.axis)
            .find(|a| !a.is_empty())
            .cloned()
            .unwrap_or_default(),
        measurements,
        failed,
        runs: got.into_iter().map(|g| g.run).collect(),
        notes,
        ..Report::default()
    })
}
fn histogram(values: &[(f64, &str)], from: f64, to: f64) -> Option<Histogram> {
    if values.len() < 5 || to <= from {
        return None;
    }
    let bins = ((values.len() as f64).sqrt().ceil() as usize).clamp(5, 24);
    let mut counts = vec![0; bins];
    for (v, _) in values {
        let at = ((v - from) / (to - from) * bins as f64) as usize;
        counts[at.min(bins - 1)] += 1;
    }
    Some(Histogram { from, to, counts })
}
