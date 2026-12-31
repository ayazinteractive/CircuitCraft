//! Simulation: single runs, sweeps, Monte Carlo and the measurements of the project.
use crate::run::{Empty, Res, bad, cancelled, err, failed, missing, params, parse};
use crate::{Access, CommandSpec, Effect};
use cc_model::*;
use cc_spice::study::{self, MonteCarlo, Spread, Step, Study};
use cc_spice::{Settings, expr, measure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

#[derive(Deserialize)]
#[serde(untagged)]
enum Given {
    Number(f64),
    Text(String),
}
params! {
    Deck { analysis: Option<Analysis>, #[serde(default)] options: Settings }
    Run { analysis: Option<Analysis>, #[serde(default)] options: Settings, measure: Option<Vec<Value>> }
    Sweep {
        analysis: Option<Analysis>, #[serde(default)] options: Settings, measure: Option<Vec<Value>>,
        #[serde(default)] signals: Vec<String>, vary: String, values: Option<Vec<Value>>,
        from: Option<f64>, to: Option<f64>, points: Option<usize>, #[serde(default)] log: bool
    }
    Monte {
        analysis: Option<Analysis>, #[serde(default)] options: Settings, measure: Option<Vec<Value>>,
        #[serde(default)] signals: Vec<String>, runs: Option<usize>, seed: Option<u64>,
        #[serde(default)] distribution: Spread, #[serde(default)] tolerances: BTreeMap<char, f64>,
        worst_case: Option<bool>
    }
    Name { name: String }
}

macro_rules! piece {
    (analysis) => { r#""analysis":{"description":"Seconds, hertz, volts; output is a net, source a designator. Fft is the spectrum of a transient; window none is right when the span holds whole periods","oneOf":[{"const":"Op"},{"type":"object","properties":{"Transient":{"type":"object","properties":{"step":{"type":"number"},"stop":{"type":"number"},"start":{"type":"number"}},"required":["step","stop","start"],"additionalProperties":false}},"required":["Transient"],"additionalProperties":false},{"type":"object","properties":{"Ac":{"type":"object","properties":{"points_per_decade":{"type":"integer","minimum":1},"from_hz":{"type":"number"},"to_hz":{"type":"number"}},"required":["points_per_decade","from_hz","to_hz"],"additionalProperties":false}},"required":["Ac"],"additionalProperties":false},{"type":"object","properties":{"DcSweep":{"type":"object","properties":{"source":{"type":"string"},"from":{"type":"number"},"to":{"type":"number"},"step":{"type":"number"}},"required":["source","from","to","step"],"additionalProperties":false}},"required":["DcSweep"],"additionalProperties":false},{"type":"object","properties":{"Noise":{"type":"object","properties":{"output":{"type":"string"},"source":{"type":"string"},"points_per_decade":{"type":"integer","minimum":1},"from_hz":{"type":"number"},"to_hz":{"type":"number"}},"required":["output","source","points_per_decade","from_hz","to_hz"],"additionalProperties":false}},"required":["Noise"],"additionalProperties":false},{"type":"object","properties":{"TransferFunction":{"type":"object","properties":{"output":{"type":"string"},"source":{"type":"string"}},"required":["output","source"],"additionalProperties":false}},"required":["TransferFunction"],"additionalProperties":false},{"type":"object","properties":{"Fft":{"type":"object","properties":{"step":{"type":"number"},"stop":{"type":"number"},"start":{"type":"number"},"window":{"enum":["none","hanning","hamming","blackman","flattop"]}},"required":["step","stop","start","window"],"additionalProperties":false}},"required":["Fft"],"additionalProperties":false}]}"# };
    (options) => { r#""options":{"type":"object","description":"For a circuit that does not converge: method gear, reltol 0.01, gmin 1e-10","properties":{"temperature":{"type":"number","description":"°C"},"reltol":{"type":"number"},"gmin":{"type":"number"},"method":{"enum":["trapezoidal","gear"]}},"additionalProperties":false}"# };
    (measurement) => { r#""name":{"type":"string"},"kind":{"enum":["value","min","max","peak_to_peak","average","rms","period","frequency","rise_time","fall_time","overshoot","gain","bandwidth","lower_corner","upper_corner","unity_gain","gain_margin","phase_margin","thd"]},"signal":{"type":"string","description":"v(out), i(R1.1), an expression such as v(out)/v(in), or a figure: onoise_total, inoise_total, noise(R1), gain, input_impedance, output_impedance"},"at":{"type":"number","description":"Where value is read, or the fundamental of thd"},"from":{"type":"number"},"to":{"type":"number"}"# };
    (measure) => { concat!(r#""measure":{"type":"array","description":"Names of the project's measurements, or new ones; default: the project's that fit the analysis","items":{"oneOf":[{"type":"string"},{"type":"object","properties":{"#, piece!(measurement), r#"},"required":["name","kind","signal"],"additionalProperties":false}]}}"#) };
    (signals) => { r#""signals":{"type":"array","description":"Curves to return for every run, such as v(out); leave out for the numbers only","items":{"type":"string"}}"# };
}
macro_rules! command {
    ($id:literal, $label:literal, $icon:literal, $key:expr, $effect:ident, $($input:expr),+) => {
        CommandSpec {
            id: $id,
            label: $label,
            icon: $icon,
            shortcut: $key,
            effect: Effect::$effect,
            input: concat!($($input),+),
        }
    };
}
pub const COMMANDS: &[CommandSpec] = &[
    command!(
        "sim.deck",
        "Show SPICE deck",
        "simulate",
        None,
        Read,
        r#"{"type":"object","properties":{"#,
        piece!(analysis),
        ",",
        piece!(options),
        r#"},"additionalProperties":false}"#
    ),
    command!(
        "sim.run",
        "Run simulation",
        "run",
        Some("F5"),
        Read,
        r#"{"type":"object","properties":{"#,
        piece!(analysis),
        ",",
        piece!(options),
        ",",
        piece!(measure),
        r#"},"additionalProperties":false}"#
    ),
    command!(
        "sim.sweep",
        "Parameter sweep",
        "simulate",
        None,
        Read,
        r#"{"type":"object","description":"Runs the analysis once for every value. Give values, or from, to and points","properties":{"#,
        piece!(analysis),
        ",",
        piece!(options),
        ",",
        piece!(measure),
        ",",
        piece!(signals),
        r#","vary":{"type":"string","description":"Designator of a resistor, capacitor, inductor or source, or temperature"},"values":{"type":"array","minItems":1,"items":{"type":["number","string"]},"description":"Numbers, or texts such as 4k7 and SIN(0 2 1k)"},"from":{"type":"number"},"to":{"type":"number"},"points":{"type":"integer","minimum":2,"maximum":2000},"log":{"type":"boolean","description":"Points spaced by equal factors"}},"required":["vary"],"additionalProperties":false}"#
    ),
    command!(
        "sim.monte_carlo",
        "Monte Carlo",
        "simulate",
        None,
        Read,
        r#"{"type":"object","description":"Runs the analysis with parts anywhere in their tolerance: the field tolerance of a part (1%), else R 1 %, C 10 %, L 20 % and exact sources. The same seed gives the same numbers","properties":{"#,
        piece!(analysis),
        ",",
        piece!(options),
        ",",
        piece!(measure),
        ",",
        piece!(signals),
        r#","runs":{"type":"integer","minimum":1,"maximum":2000,"description":"Default 100"},"seed":{"type":"integer","minimum":0,"description":"Default 1"},"distribution":{"enum":["gaussian","uniform"],"description":"gaussian: the tolerance is three standard deviations"},"tolerances":{"type":"object","description":"Percent for parts without the field","properties":{"R":{"type":"number"},"C":{"type":"number"},"L":{"type":"number"},"V":{"type":"number"},"I":{"type":"number"}},"additionalProperties":false},"worst_case":{"type":"boolean","description":"Also run every part at both ends of its tolerance and all of them at the bad ends; default true"}},"additionalProperties":false}"#
    ),
    command!(
        "measure.set",
        "Add or change measurement",
        "plot",
        None,
        Edit,
        r#"{"type":"object","description":"A number that every simulation of the project reports; one with this name is replaced","properties":{"#,
        piece!(measurement),
        r#"},"required":["name","kind","signal"],"additionalProperties":false}"#
    ),
    command!(
        "measure.delete",
        "Delete measurement",
        "delete",
        None,
        Edit,
        r#"{"type":"object","properties":{"name":{"type":"string"}},"required":["name"],"additionalProperties":false}"#
    ),
    command!(
        "measure.list",
        "List measurements",
        "plot",
        None,
        Read,
        r#"{"type":"object","properties":{},"additionalProperties":false}"#
    ),
];

/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "sim.deck" => parse::<Deck>(v).and_then(|q| {
            Ok(json!({"deck": deck(next, &analysis(next, q.analysis), &q.options)?}))
        }),
        "sim.run" => parse(v).and_then(|q| once(next, q, access)),
        "sim.sweep" => parse(v).and_then(|q| sweep(next, q, access)),
        "sim.monte_carlo" => parse(v).and_then(|q| monte_carlo(next, q, access)),
        "measure.set" => parse(v).and_then(|q| set(next, q)),
        "measure.delete" => parse::<Name>(v).and_then(|q| {
            let at = saved(next, &q.name)?;
            Arc::make_mut(next).measurements.remove(at);
            Ok(json!({}))
        }),
        "measure.list" => parse::<Empty>(v).map(|_| json!({"measurements": next.measurements})),
        _ => return None,
    })
}
fn saved(p: &Project, name: &str) -> Res<usize> {
    let mut all = p.measurements.iter();
    all.position(|m| m.name == name).ok_or_else(|| {
        let names: Vec<_> = p.measurements.iter().map(|m| m.name.as_str()).collect();
        let list = if names.is_empty() {
            "none yet; add one with measure.set".into()
        } else {
            names.join(", ")
        };
        missing(&format!("measurement \"{name}\" (the project has {list})"))
    })
}
fn check(m: &Measurement) -> Res<()> {
    if m.name.trim().is_empty() || m.name.len() > 80 || m.name.contains(char::is_control) {
        return Err(bad(
            "name",
            "A measurement needs a name of up to 80 characters",
        ));
    }
    let signal = m.signal.trim().to_lowercase();
    let figure = signal.starts_with("noise(")
        || [
            "onoise",
            "inoise",
            "onoise_total",
            "inoise_total",
            "gain",
            "input_impedance",
            "output_impedance",
        ]
        .contains(&signal.as_str());
    if !figure {
        expr::parse(&m.signal).map_err(|e| bad("signal", e))?;
    }
    Ok(())
}
fn set(next: &mut Arc<Project>, m: Measurement) -> Res<Value> {
    check(&m)?;
    let all = &mut Arc::make_mut(next).measurements;
    match all.iter_mut().find(|x| x.name == m.name) {
        Some(x) => *x = m,
        None => all.push(m),
    }
    Ok(json!({}))
}

fn analysis(p: &Project, a: Option<Analysis>) -> Analysis {
    a.or_else(|| p.analyses.values().next().cloned())
        .unwrap_or(Analysis::Op)
}
fn deck(p: &Project, a: &Analysis, set: &Settings) -> Res<String> {
    cc_spice::deck_with(p, a, set).map_err(|f| {
        let m: Vec<_> = f.into_iter().map(|f| f.message).collect();
        err("deck", m.join("; "))
    })
}
/// The measurements asked for, or those of the project that this analysis can have.
fn wanted(p: &Project, a: &Analysis, ask: Option<Vec<Value>>) -> Res<Vec<Measurement>> {
    let axis = measure::axis_of(a);
    let Some(ask) = ask else {
        // A value at the end of a frequency axis is not what "value" was saved for.
        let odd = |m: &Measurement| {
            m.kind == Measure::Value && m.at.is_none() && matches!(axis, "frequency" | "spectrum")
        };
        let all = p.measurements.iter();
        let all = all.filter(|m| measure::fits(m, axis).is_ok() && !odd(m));
        return Ok(all.cloned().collect());
    };
    ask.into_iter()
        .map(|v| {
            // Read by hand, so that the message names the field that is wrong.
            let m = match v {
                Value::String(name) => p.measurements[saved(p, &name)?].clone(),
                v => parse::<Measurement>(&v).map_err(|e| bad("measure", e.message))?,
            };
            check(&m)?;
            measure::fits(&m, axis)
                .map_err(|what| bad("measure", format!("{} needs {what}", m.name)))?;
            Ok(m)
        })
        .collect()
}
fn once(p: &Project, q: Run, access: &Access) -> Res<Value> {
    let a = analysis(p, q.analysis);
    let measure = wanted(p, &a, q.measure)?;
    let r = cc_spice::run(&deck(p, &a, &q.options)?, &access.cancel);
    cancelled(&access.cancel)?;
    let r = r.map_err(failed)?;
    let measured: Vec<Value> = measure
        .iter()
        .map(|m| match measure::evaluate(&r, m) {
            Ok(f) => {
                let mut out = json!({"name": m.name, "value": f.value, "unit": f.unit});
                if let Some(note) = f.note {
                    out["note"] = json!(note);
                }
                out
            }
            Err(e) => json!({"name": m.name, "problem": e}),
        })
        .collect();
    let mut out =
        json!({"axis": r.axis, "x": r.x, "vectors": r.vectors, "phase": r.phase, "log": r.log});
    if !r.window.is_empty() {
        out["window"] = json!(r.window);
    }
    if !r.figures.is_empty() {
        out["figures"] = json!(r.figures);
    }
    if !measured.is_empty() {
        out["measurements"] = json!(measured);
    }
    Ok(out)
}

/// Without a measurement, the usual one of every curve.
fn usual(a: &Analysis, signals: &[String]) -> Vec<Measurement> {
    let one = |kind, signal: &str| Measurement {
        name: match kind {
            Measure::Value => signal.to_string(),
            _ => format!("{} of {signal}", json!(kind).as_str().unwrap_or_default()),
        },
        kind,
        signal: signal.into(),
        at: None,
        from: None,
        to: None,
    };
    match a {
        Analysis::Noise { .. } => vec![
            one(Measure::Value, "onoise_total"),
            one(Measure::Value, "inoise_total"),
        ],
        Analysis::TransferFunction { .. } => ["gain", "input_impedance", "output_impedance"]
            .map(|s| one(Measure::Value, s))
            .into(),
        _ => {
            let kind = match a {
                Analysis::Ac { .. } => Measure::Gain,
                Analysis::Transient { .. } => Measure::Max,
                Analysis::Fft { .. } => Measure::Thd,
                _ => Measure::Value,
            };
            signals.iter().map(|s| one(kind, s)).collect()
        }
    }
}
/// Runs a study with everything that a sweep and Monte Carlo share.
fn many(
    p: &Project,
    a: Analysis,
    settings: Settings,
    ask: Option<Vec<Value>>,
    signals: &[String],
    access: &Access,
    go: impl FnOnce(&Study) -> Result<study::Report, String>,
) -> Res<Value> {
    for s in signals {
        if !["onoise", "inoise"].contains(&s.trim().to_lowercase().as_str()) {
            expr::parse(s).map_err(|e| bad("signals", format!("{s}: {e}")))?;
        }
    }
    let mut measure = wanted(p, &a, ask)?;
    if measure.is_empty() {
        measure = usual(&a, signals);
    }
    if measure.is_empty() {
        return Err(bad(
            "measure",
            "Say what to compare: measure, or signals such as v(out)",
        ));
    }
    if measure.len() > 50 || signals.len() > 20 {
        return Err(bad("measure", "At most 50 measurements and 20 signals"));
    }
    // Every channel has its own parts.
    let p = &*p.expanded();
    // What the design itself gets wrong is said once, before anything runs.
    deck(p, &a, &settings)?;
    for n in access.progress.iter() {
        n.store(0, Relaxed);
    }
    let r = go(&Study {
        project: p,
        analysis: &a,
        settings,
        measure: &measure,
        signals,
        cancel: &access.cancel,
        progress: &access.progress,
    });
    cancelled(&access.cancel)?;
    Ok(json!(r.map_err(failed)?))
}
fn sweep(p: &Project, q: Sweep, access: &Access) -> Res<Value> {
    let steps = match (q.values, q.from, q.to) {
        (Some(all), None, None) => all
            .into_iter()
            .map(|v| match serde_json::from_value(v) {
                Ok(Given::Number(v)) => Ok(Step::Number(v)),
                Ok(Given::Text(t)) => Ok(Step::Text(t)),
                Err(_) => Err(bad("values", "Values are numbers or texts such as 4k7")),
            })
            .collect::<Res<Vec<_>>>()?,
        (None, Some(a), Some(b)) => {
            let n = q.points.unwrap_or(11);
            if !(2..=study::MAX_RUNS).contains(&n) {
                return Err(bad(
                    "points",
                    format!("Use 2 to {} points", study::MAX_RUNS),
                ));
            }
            if q.log && (a <= 0.0 || b <= 0.0) {
                return Err(bad("log", "A logarithmic sweep needs from and to above 0"));
            }
            let at = |i: usize| i as f64 / (n - 1) as f64;
            (0..n)
                .map(|i| match (i, q.log) {
                    // The ends exactly as they were given.
                    (0, _) => a,
                    _ if i + 1 == n => b,
                    (_, true) => a * (b / a).powf(at(i)),
                    _ => a + (b - a) * at(i),
                })
                .map(Step::Number)
                .collect()
        }
        _ => {
            return Err(bad(
                "values",
                "Give either values, or from and to (with points and log)",
            ));
        }
    };
    let a = analysis(p, q.analysis);
    many(p, a, q.options, q.measure, &q.signals, access, |s| {
        study::sweep(s, &q.vary, &steps)
    })
}
fn monte_carlo(p: &Project, q: Monte, access: &Access) -> Res<Value> {
    if let Some((k, _)) = q
        .tolerances
        .iter()
        .find(|(k, v)| !"RCLVI".contains(**k) || !(0.0..100.0).contains(*v))
    {
        return Err(bad(
            "tolerances",
            format!("{k}: use R, C, L, V or I with a percentage from 0 to below 100"),
        ));
    }
    let ask = MonteCarlo {
        runs: q.runs.unwrap_or(100),
        seed: q.seed.unwrap_or(1),
        spread: q.distribution,
        defaults: q.tolerances,
        worst: q.worst_case.unwrap_or(true),
    };
    let a = analysis(p, q.analysis);
    many(p, a, q.options, q.measure, &q.signals, access, |s| {
        study::monte_carlo(s, &ask)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    fn ok(s: &mut Session, id: &str, v: Value) -> Value {
        s.execute(id, &v).unwrap_or_else(|e| panic!("{id}: {e:?}"))
    }
    #[test]
    fn measurements_live_in_the_project() {
        let mut s = Session::new(samples::divider());
        let m = |name: &str, kind: &str, signal: &str| json!({"name": name, "kind": kind, "signal": signal});
        ok(&mut s, "measure.set", m("top", "max", "v(in)"));
        ok(&mut s, "measure.set", m("bw", "bandwidth", "v(in)"));
        ok(&mut s, "measure.set", m("top", "min", "v(in)"));
        assert_eq!((s.project().measurements.len(), s.undo_depth()), (2, 3));
        // It survives the disk, and a project without any does not mention them.
        let dir = std::env::temp_dir().join(format!("cc-sim-{}", String::from(SheetId::new())));
        io::save(s.project(), &dir).unwrap();
        assert_eq!(
            io::load(&dir).unwrap().measurements,
            s.project().measurements
        );
        for name in ["top", "bw"] {
            ok(&mut s, "measure.delete", json!({"name": name}));
        }
        io::save(s.project(), &dir).unwrap();
        let text = std::fs::read_to_string(dir.join("project.ccraft")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!text.contains("measurements"));
        for (id, v, field) in [
            ("measure.set", m("", "max", "v(in)"), Some("name")),
            ("measure.set", m("a", "max", "v(in"), Some("signal")),
            ("measure.set", m("a", "highest", "v(in)"), Some("highest")),
            ("measure.delete", json!({"name": "x"}), None),
        ] {
            let before = s.project().clone();
            assert_eq!(s.execute(id, &v).unwrap_err().field.as_deref(), field);
            assert_eq!(*s.project(), before);
        }
    }
    #[test]
    fn a_run_reports_the_saved_measurements_that_fit() {
        let mut s = Session::new(samples::divider());
        ok(
            &mut s,
            "measure.set",
            json!({"name": "top", "kind": "max", "signal": "v(in)"}),
        );
        ok(
            &mut s,
            "measure.set",
            json!({"name": "bw", "kind": "bandwidth", "signal": "v(in)"}),
        );
        let nets = ok(&mut s, "sim.run", json!({"analysis": "Op"}));
        assert_eq!(nets["measurements"].as_array().unwrap().len(), 1, "{nets}");
        let e = s
            .execute("sim.run", &json!({"analysis": "Op", "measure": ["bw"]}))
            .unwrap_err();
        assert!(e.message.contains("AC analysis"), "{}", e.message);
    }
    #[test]
    fn sweeps_and_monte_carlo_change_nothing() {
        let mut s = Session::new(samples::divider());
        let before = s.project().clone();
        let volts = |v: &Value| v["measurements"][0]["max"].as_f64().unwrap();
        let v = ok(&mut s, "sim.run", json!({"analysis": "Op"}));
        let signal = v["vectors"]
            .as_object()
            .unwrap()
            .keys()
            .find(|k| k.starts_with("v("))
            .unwrap()
            .clone();
        let ask = json!({"analysis": "Op", "vary": "V1", "from": 1, "to": 100, "points": 3, "log": true, "signals": [signal]});
        let v = ok(&mut s, "sim.sweep", ask);
        assert_eq!(v["runs"][1]["at"], 10.0);
        assert!(volts(&v) > 0.0);
        let access = Access::default();
        let ask = json!({"analysis": "Op", "runs": 5, "measure": [{"name": "o", "kind": "value", "signal": signal}]});
        let v = s.execute_with("sim.monte_carlo", &ask, &access).unwrap();
        assert_eq!(v["runs"].as_array().unwrap().len(), 6);
        let [done, all] = [0, 1].map(|i| access.progress[i].load(Relaxed));
        assert!(done == all && all > 6);
        for (id, ask, field) in [
            ("sim.sweep", json!({"vary": "R1"}), "values"),
            (
                "sim.sweep",
                json!({"vary": "R1", "values": [1], "signals": ["v(", ]}),
                "signals",
            ),
            (
                "sim.sweep",
                json!({"vary": "R1", "from": 0, "to": 1, "log": true}),
                "log",
            ),
            (
                "sim.sweep",
                json!({"analysis": "Op", "vary": "R1", "values": [1]}),
                "measure",
            ),
            (
                "sim.monte_carlo",
                json!({"tolerances": {"Q": 1}}),
                "tolerances",
            ),
            ("sim.monte_carlo", json!({"runs": 5, "speed": 1}), "speed"),
        ] {
            let e = s.execute(id, &ask).unwrap_err();
            assert_eq!(e.field.as_deref(), Some(field), "{id} {e:?}");
        }
        access.cancel.cancel();
        let ask = json!({"vary": "R1", "values": [1], "signals": ["v(in)"]});
        let e = s.execute_with("sim.sweep", &ask, &access).unwrap_err();
        assert_eq!(e.code, "cancelled");
        assert!(Arc::ptr_eq(&before, s.project()));
    }
}
