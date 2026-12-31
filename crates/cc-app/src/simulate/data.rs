//! The signals of one run: results, their phase and calculated traces.
use cc_canvas::plot::sample;
use cc_spice::{
    RunData,
    expr::{calculate, finite},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Voltage,
    Current,
    Phase,
    Calculated,
}
impl Group {
    pub const ALL: [(Group, &'static str); 4] = [
        (Group::Voltage, "Voltages"),
        (Group::Current, "Currents"),
        (Group::Phase, "Phase"),
        (Group::Calculated, "Calculated"),
    ];
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Op,
    Time,
    Ac,
    Dc,
    Noise,
    Spectrum,
    /// A number of the results over the value that a sweep changed.
    Sweep,
}
impl Kind {
    pub fn of(d: &RunData) -> Self {
        let axis = d.axis.to_lowercase();
        match () {
            _ if d.x.len() < 2 => Kind::Op,
            _ if axis == "noise" => Kind::Noise,
            _ if axis == "spectrum" => Kind::Spectrum,
            _ if axis == "sweep of" => Kind::Sweep,
            _ if !d.phase.is_empty() || axis.contains("freq") => Kind::Ac,
            _ if axis.contains("time") => Kind::Time,
            _ => Kind::Dc,
        }
    }
    pub fn unit(self) -> &'static str {
        match self {
            Kind::Time => "s",
            Kind::Ac | Kind::Noise | Kind::Spectrum => "Hz",
            Kind::Dc => "V",
            Kind::Op | Kind::Sweep => "",
        }
    }
    /// The heading of the x column in an export.
    pub fn axis(self) -> &'static str {
        match self {
            Kind::Time => "time (s)",
            Kind::Ac | Kind::Noise | Kind::Spectrum => "frequency (Hz)",
            Kind::Dc | Kind::Sweep => "sweep",
            Kind::Op => "point",
        }
    }
}
#[derive(Clone, Debug)]
enum Values {
    Vector,
    Phase,
    Own(Vec<f64>),
}
#[derive(Clone, Debug)]
pub struct Signal {
    /// What a legend, an expression and the CSV heading call it: "v(out)", "ph(v(out))" or the expression.
    pub name: String,
    /// The magnitude's name: a signal and its phase have the same color.
    pub base: String,
    pub group: Group,
    pub unit: String,
    values: Values,
}
impl Signal {
    pub fn y<'a>(&'a self, d: &'a RunData) -> &'a [f64] {
        let of = |m: &'a std::collections::BTreeMap<String, Vec<f64>>| {
            m.get(&self.base).map_or(&[][..], Vec::as_slice)
        };
        match &self.values {
            Values::Vector => of(&d.vectors),
            Values::Phase => of(&d.phase),
            Values::Own(v) => v,
        }
    }
}
pub fn phase_name(base: &str) -> String {
    format!("ph({base})")
}
fn db(v: &f64) -> f64 {
    finite(20.0 * v.abs().log10())
}

/// All signals of a run, and the reason for every expression that has none.
pub fn signals(
    d: &RunData,
    exprs: &[String],
    decibel: bool,
) -> (Vec<Signal>, Vec<(String, String)>) {
    let kind = Kind::of(d);
    let ac = kind == Kind::Ac;
    let levels = matches!(kind, Kind::Ac | Kind::Spectrum);
    let level = |unit: &str, y: Vec<f64>| {
        if ac && decibel {
            ("dB".to_string(), y.iter().map(db).collect())
        } else {
            (unit.to_string(), y)
        }
    };
    let mut out = Vec::new();
    for (name, y) in &d.vectors {
        let (group, unit) = if let Some(f) = d.figures.get(name) {
            (Group::Calculated, f.unit.as_str())
        } else if kind == Kind::Noise {
            (Group::Voltage, "V/√Hz")
        } else if name.starts_with('i') {
            (Group::Current, "A")
        } else {
            (Group::Voltage, "V")
        };
        let own = levels && decibel;
        out.push(Signal {
            name: name.clone(),
            base: name.clone(),
            group,
            unit: match (own, unit) {
                (true, "Ω") => "dBΩ",
                (true, _) => "dB",
                _ => unit,
            }
            .into(),
            values: if own {
                Values::Own(y.iter().map(db).collect())
            } else {
                Values::Vector
            },
        });
    }
    out.extend(d.phase.keys().map(|name| Signal {
        name: phase_name(name),
        base: name.clone(),
        group: Group::Phase,
        unit: "°".into(),
        values: Values::Phase,
    }));
    let mut failed = Vec::new();
    for text in exprs {
        match calculate(d, text) {
            Err(e) => failed.push((text.clone(), e)),
            Ok((unit, y, phase)) => {
                let signal = |name: String, group, unit, y| Signal {
                    name,
                    base: text.clone(),
                    group,
                    unit,
                    values: Values::Own(y),
                };
                let (unit, y) = if phase.is_some() {
                    level(&unit, y)
                } else {
                    (unit, y)
                };
                out.push(signal(text.clone(), Group::Calculated, unit, y));
                out.extend(
                    phase.map(|p| signal(phase_name(text), Group::Calculated, "°".into(), p)),
                );
            }
        }
    }
    (out, failed)
}
#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    pub names: Vec<String>,
    /// Share of the height.
    pub weight: f32,
}
impl Pane {
    pub fn new(names: Vec<String>) -> Self {
        Pane { names, weight: 1.0 }
    }
}
/// One plot per unit for these signals, with the phases below their magnitudes.
pub fn arrange(all: &[Signal], bases: &[String]) -> Vec<Pane> {
    let mut out: Vec<(String, Pane)> = Vec::new();
    for s in all.iter().filter(|s| bases.contains(&s.base)) {
        match out.iter_mut().find(|p| p.0 == s.unit) {
            Some(p) => p.1.names.push(s.name.clone()),
            None => out.push((s.unit.clone(), Pane::new(vec![s.name.clone()]))),
        }
    }
    out.sort_by_key(|p| p.0 == "°");
    out.into_iter().map(|p| p.1).collect()
}

/// A field of a CSV file.
pub fn quote(s: String) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}
/// The heading of a column.
pub fn head(name: &str, unit: &str) -> String {
    let unit = if unit.is_empty() {
        String::new()
    } else {
        format!(" ({unit})")
    };
    quote(format!("{name}{unit}"))
}
/// The visible samples of these signals. A signal without a value at a point leaves the field empty.
pub fn csv(d: &RunData, shown: &[&Signal], (a, b): (f64, f64)) -> String {
    let heads: Vec<_> = std::iter::once(Kind::of(d).axis().to_string())
        .chain(shown.iter().map(|s| head(&s.name, &s.unit)))
        .collect();
    let mut out = heads.join(",") + "\n";
    for (i, x) in d.x.iter().enumerate().filter(|x| *x.1 >= a && *x.1 <= b) {
        out += &x.to_string();
        for s in shown {
            out.push(',');
            if let Some(v) = s.y(d).get(i).filter(|v| v.is_finite()) {
                out += &v.to_string();
            }
        }
        out.push('\n');
    }
    out
}

/// Value of a result at a point of the axis; the last one of an operating point.
pub fn value(d: &RunData, name: &str, at: f64) -> Option<f64> {
    let y = d.vectors.get(name)?;
    if d.x.len() < 2 {
        return y.first().copied().filter(|v| v.is_finite());
    }
    sample(&d.x, y, at).filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    /// Name, values and phase.
    type Row<'a> = (&'a str, &'a [f64], &'a [f64]);
    fn run(axis: &str, x: &[f64], v: &[Row]) -> RunData {
        let of = |f: fn(&Row) -> Vec<f64>| -> BTreeMap<_, _> {
            let all = v.iter().map(|q| (q.0.to_string(), f(q)));
            all.filter(|q| !q.1.is_empty()).collect()
        };
        RunData {
            axis: axis.into(),
            x: x.to_vec(),
            vectors: of(|q| q.1.to_vec()),
            phase: of(|q| q.2.to_vec()),
            ..Default::default()
        }
    }
    #[test]
    fn ac_shows_decibels_and_phase_in_two_plots() {
        let d = run(
            "frequency",
            &[1.0, 10.0],
            &[
                ("v(in)", &[1.0, 1.0], &[0.0, 0.0]),
                ("v(out)", &[1.0, 0.0], &[0.0, -90.0]),
            ],
        );
        let texts = ["v(in)-v(out)", "db(v(out)/v(in))", "v(x)"].map(String::from);
        let (all, failed) = signals(&d, &texts, true);
        let find = |n: &str| all.iter().find(|s| s.name == n).unwrap();
        assert_eq!(find("v(out)").unit, "dB");
        assert!(find("v(out)").y(&d)[1].is_nan());
        assert_eq!(find("ph(v(out))").y(&d), [0.0, -90.0]);
        assert_eq!(find("ph(v(in)-v(out))").unit, "°");
        assert_eq!(find("db(v(out)/v(in))").y(&d)[0], 0.0);
        assert!(!all.iter().any(|s| s.name.starts_with("ph(db")));
        assert_eq!(failed.len(), 1);
        assert!(failed[0].1.contains("v(x)"));
        let panes = arrange(&all, &["v(in)".into(), "v(out)".into()]);
        assert_eq!(panes.len(), 2);
        assert_eq!(panes[1].names, ["ph(v(in))", "ph(v(out))"]);
        assert_eq!(signals(&d, &[], false).0[0].unit, "V");
    }
    #[test]
    fn csv_has_the_visible_rows_and_quoted_names() {
        let y = [0.0, f64::NAN, 2.5, 3.0];
        let d = run("time", &[0.0, 1.0, 2.0, 3.0], &[("v(a,b)", &y, &[])]);
        let (all, _) = signals(&d, &[], true);
        let text = csv(&d, &[&all[0]], (0.5, 2.0));
        assert_eq!(text, "time (s),\"v(a,b) (V)\"\n1,\n2,2.5\n");
    }
}
