//! The signals of one run: results, their phase and calculated traces.
use super::expr;
use cc_canvas::plot::sample;
use cc_spice::RunData;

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
}
impl Kind {
    pub fn of(d: &RunData) -> Self {
        let axis = d.axis.to_lowercase();
        match () {
            _ if d.x.len() < 2 => Kind::Op,
            _ if !d.phase.is_empty() || axis.contains("freq") => Kind::Ac,
            _ if axis.contains("time") => Kind::Time,
            _ => Kind::Dc,
        }
    }
    pub fn unit(self) -> &'static str {
        match self {
            Kind::Time => "s",
            Kind::Ac => "Hz",
            Kind::Dc => "V",
            Kind::Op => "",
        }
    }
    /// The heading of the x column in an export.
    pub fn axis(self) -> &'static str {
        match self {
            Kind::Time => "time (s)",
            Kind::Ac => "frequency (Hz)",
            Kind::Dc => "sweep",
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
/// A gap instead of an infinity, so one zero in a logarithm does not flatten the whole plot.
fn finite(v: f64) -> f64 {
    if v.is_finite() { v } else { f64::NAN }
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
    let ac = Kind::of(d) == Kind::Ac;
    let level = |unit: &str, y: Vec<f64>| {
        if ac && decibel {
            ("dB".to_string(), y.iter().map(db).collect())
        } else {
            (unit.to_string(), y)
        }
    };
    let mut out = Vec::new();
    for (name, y) in &d.vectors {
        let (group, unit) = if name.starts_with('i') {
            (Group::Current, "A")
        } else {
            (Group::Voltage, "V")
        };
        let own = ac && decibel;
        out.push(Signal {
            name: name.clone(),
            base: name.clone(),
            group,
            unit: if own { "dB" } else { unit }.into(),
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
type Calculated = (String, Vec<f64>, Option<Vec<f64>>);
fn calculate(d: &RunData, text: &str) -> Result<Calculated, String> {
    let e = expr::parse(text)?;
    let missing = |n: &String| format!("There is no result {n} in this run");
    let find = |n: &String| {
        let y = d.vectors.get(n).ok_or_else(|| missing(n))?;
        Ok((y.as_slice(), d.phase.get(n).map(Vec::as_slice)))
    };
    let from = e.names.iter().map(find);
    let from = from.collect::<Result<Vec<_>, String>>()?;
    let at = |i: usize| {
        e.at(&|k| {
            let (y, phase) = from[k];
            let m = y.get(i).copied().unwrap_or(f64::NAN);
            let Some(p) = phase.and_then(|p| p.get(i)) else {
                return (m, 0.0);
            };
            let (sin, cos) = p.to_radians().sin_cos();
            (m * cos, m * sin)
        })
    };
    let points = (0..d.x.len()).map(at);
    let (y, phase) = if d.phase.is_empty() || e.real() {
        (points.map(|v| finite(v.0)).collect::<Vec<_>>(), None)
    } else {
        let (m, p) = points
            .map(|v| (finite(v.0.hypot(v.1)), finite(v.1.atan2(v.0).to_degrees())))
            .unzip();
        (m, Some(p))
    };
    if y.iter().all(|v| v.is_nan()) {
        return Err("It has no value anywhere: check for a division by zero or a logarithm".into());
    }
    Ok((e.unit(), y, phase))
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

/// The visible samples of these signals. A signal without a value at a point leaves the field empty.
pub fn csv(d: &RunData, shown: &[&Signal], (a, b): (f64, f64)) -> String {
    let quote = |s: String| {
        if s.contains([',', '"', '\n']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s
        }
    };
    let title = |s: &&Signal| {
        let unit = if s.unit.is_empty() {
            String::new()
        } else {
            format!(" ({})", s.unit)
        };
        quote(format!("{}{unit}", s.name))
    };
    let heads: Vec<_> = std::iter::once(Kind::of(d).axis().to_string())
        .chain(shown.iter().map(title))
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
            log: vec![],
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
