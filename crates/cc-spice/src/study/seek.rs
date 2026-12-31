//! Goal seek: the value of a part that gives a measurement its wanted number.
use super::{Case, Got, Report, Step, Study, report, run_all, vary};
use cc_geom::units;
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering::Relaxed;

pub struct Goal<'a> {
    pub vary: &'a str,
    pub from: f64,
    pub to: f64,
    /// Points spaced by equal factors.
    pub log: bool,
    pub goal: f64,
}
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Answer {
    /// The value to use, or the best one there is when `problem` says why it is not the answer.
    pub at: Option<f64>,
    pub value: Option<f64>,
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// What else there is to know about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Other places between the bounds that also give it, each between two values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<(f64, f64)>,
}
const FIRST: usize = 17;
const NEXT: usize = 8;

/// The runs in the order of the value, and the answer. It is an error only when nothing could be simulated.
pub fn seek(s: &Study, g: &Goal) -> Result<(Report, Answer), String> {
    let [_] = s.measure else {
        return Err("A search needs one measurement".into());
    };
    let ends = [g.from, g.to, g.goal];
    if !ends.iter().all(|v| v.is_finite()) || g.from == g.to {
        return Err("The bounds must be two different numbers".into());
    }
    let (from, to) = (g.from.min(g.to), g.from.max(g.to));
    if g.log && from <= 0.0 {
        return Err("Equal factors need bounds above 0".into());
    }
    let between = |a: f64, b: f64, k: f64| {
        if g.log {
            a * (b / a).powf(k)
        } else {
            a + (b - a) * k
        }
    };
    let mut all: Vec<(f64, Got)> = Vec::new();
    let try_all = |points: Vec<f64>, all: &mut Vec<(f64, Got)>| -> Result<(), String> {
        let steps: Vec<Step> = points.iter().map(|v| Step::Number(*v)).collect();
        let cases: Vec<Case> = vary::cases(s.project, g.vary, &steps)?;
        s.progress[1].fetch_add(cases.len(), Relaxed);
        all.extend(points.into_iter().zip(run_all(s, &cases, true)?));
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(())
    };
    let last = (FIRST - 1) as f64;
    let first = (0..FIRST).map(|i| match i {
        0 => from,
        _ if i + 1 == FIRST => to,
        _ => between(from, to, i as f64 / last),
    });
    try_all(first.collect(), &mut all)?;
    let read = |all: &[(f64, Got)]| -> Vec<(f64, Option<f64>)> {
        let value = |g: &Got| g.run.measures.first().copied().flatten();
        let finite = |g: &Got| value(g).filter(|v| v.is_finite());
        all.iter().map(|(x, g)| (*x, finite(g))).collect()
    };
    let error = |y: f64| (y - g.goal).abs();
    let ends = |row: &[(f64, Option<f64>)]| {
        let numbers = || row.iter().filter_map(|r| Some((r.0, r.1?)));
        let low = numbers().min_by(|a, b| a.1.total_cmp(&b.1));
        low.zip(numbers().max_by(|a, b| a.1.total_cmp(&b.1)))
    };
    let span = ends(&read(&all)).map_or(0.0, |(a, b)| b.1 - a.1);
    let enough = (g.goal.abs() * 1e-4).max(span * 1e-6);
    let hits = |y: f64| error(y) <= enough;
    // Where the goal is met: neighbours that all have it are one place, and so are two that it lies between.
    let places = |all: &[(f64, Got)]| -> Vec<[(f64, f64); 2]> {
        let mut out: Vec<[(f64, f64); 2]> = Vec::new();
        let mut last: Option<(f64, f64)> = None;
        for (x, y) in read(all) {
            let now = y.map(|y| (x, y));
            match (last, now) {
                (Some(a), Some(b)) if hits(a.1) && hits(b.1) => {
                    if let Some(place) = out.last_mut() {
                        place[1] = b;
                    }
                }
                (_, Some(b)) if hits(b.1) => out.push([b, b]),
                (Some(a), Some(b)) if !hits(a.1) && (a.1 - g.goal) * (b.1 - g.goal) < 0.0 => {
                    out.push([a, b]);
                }
                _ => {}
            }
            last = now;
        }
        out
    };
    let closest = |all: &[(f64, Got)]| {
        let row = read(all).into_iter();
        let with = row.filter_map(|(x, y)| Some((x, y?)));
        with.min_by(|a, b| error(a.1).total_cmp(&error(b.1)))
    };
    let around = |all: &mut Vec<(f64, Got)>, a: f64, b: f64| {
        let points = (1..=NEXT).map(|i| between(a, b, i as f64 / (NEXT + 1) as f64));
        // Nothing is left between neighbours in double precision.
        let points: Vec<f64> = points.filter(|x| *x > a && *x < b).collect();
        if points.is_empty() {
            return Ok(false);
        }
        try_all(points, all).map(|()| true)
    };
    let mut found = places(&all);
    // It may just touch the goal between two of them: closer and closer around the best one.
    for _ in 0..10 {
        let Some((x, _)) = closest(&all).filter(|_| found.is_empty()) else {
            break;
        };
        let k = all.iter().position(|p| p.0 == x).unwrap_or_default();
        let a = all.get(k.saturating_sub(1)).map_or(x, |p| p.0);
        let b = all.get(k + 1).map_or(x, |p| p.0);
        let mut more = false;
        for (a, b) in [(a, x), (x, b)] {
            more |= around(&mut all, a, b)?;
        }
        found = places(&all);
        // The neighbours differ from it by less than is missing: the curve does not get there.
        let row = read(&all);
        let best = closest(&all).map_or(x, |b| b.0);
        let k = row.iter().position(|r| r.0 == best).unwrap_or_default();
        let near = row.get(k.saturating_sub(1)..=(k + 1).min(row.len() - 1));
        let near = near.unwrap_or_default().iter().filter_map(|r| r.1);
        let missing = closest(&all).map_or(0.0, |b| error(b.1));
        let flat = near.map(|v| error(v) - missing).fold(0.0, f64::max) < missing;
        if !more || flat {
            break;
        }
    }
    let row = read(&all);
    let extremes = ends(&row);
    let unit = |g: &(f64, Got)| Some(g.1.figures.first()?.as_ref().ok()?.unit.clone());
    let unit = all.iter().find_map(unit).unwrap_or_default();
    let plain = |v: f64| units::format_value(v, "");
    let shown = |v: f64| units::format_value(v, &unit);
    let mut problem = None;
    let mut others = Vec::new();
    let mut note = None;
    let mut best = closest(&all);
    if let Some([mut a, mut b]) = found.first().copied() {
        others.extend(found[1..].iter().map(|[a, b]| (a.0, b.0)));
        if a.0 == from && b.0 == to && hits(a.1) && hits(b.1) {
            note = Some(
                "Every value between the bounds gives it, so this part does not decide it"
                    .to_string(),
            );
        }
        let better = |a: (f64, f64), b: (f64, f64)| error(a.1).min(error(b.1));
        for _ in 0..10 {
            if better(a, b) <= enough || !around(&mut all, a.0, b.0)? {
                break;
            }
            let inside = places(&all);
            let Some(next) = inside.iter().find(|p| p[0].0 >= a.0 && p[1].0 <= b.0) else {
                break;
            };
            [a, b] = *next;
        }
        // The answer is in this place, not in one of the others.
        let here = read(&all).into_iter().filter(|r| r.0 >= a.0 && r.0 <= b.0);
        let here = here.filter_map(|(x, y)| Some((x, y?)));
        best = here.min_by(|a, b| error(a.1).total_cmp(&error(b.1)));
        if better(a, b) > enough.max(1e-3 * g.goal.abs()) {
            problem = Some(format!(
                "The number jumps from {} to {} at {:.6e}, so no value gives {}",
                shown(a.1),
                shown(b.1),
                a.0,
                shown(g.goal)
            ));
        }
    } else {
        let none = row.iter().filter(|r| r.1.is_none()).count();
        let missing = if none > 0 {
            format!("; {none} of {} runs have no number", row.len())
        } else {
            String::new()
        };
        problem = Some(match extremes {
            Some((a, b)) => format!(
                "Between {} and {} the number stays from {} (at {}) to {} (at {}), so it never is {}{missing}. Use wider \
                 bounds or vary another part",
                plain(from),
                plain(to),
                shown(a.1),
                plain(a.0),
                shown(b.1),
                plain(b.0),
                shown(g.goal)
            ),
            None => format!(
                "No run between {} and {} has the number",
                plain(from),
                plain(to)
            ),
        });
    }
    let report = report(s, all.into_iter().map(|p| p.1).collect(), None)?;
    let first = report.measurements.first();
    if let (Some(p), None) = (&mut problem, best)
        && let Some(why) = first.and_then(|m| m.problem.as_ref())
    {
        *p = format!("{p}: {why}");
    }
    let answer = Answer {
        at: best.map(|b| b.0),
        value: best.map(|b| b.1),
        unit,
        problem,
        note,
        others,
    };
    Ok((report, answer))
}
