//! What parts take and give, against their rating.
use crate::{RunData, measure};
use cc_geom::units;
use cc_model::{Project, Symbol};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PartPower {
    pub part: String,
    /// In watts over the whole run; below zero for a part that supplies it.
    pub average: f64,
    /// The largest at any time.
    pub peak: f64,
    /// The field `power`, or a "0.1W" in the value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<f64>,
    /// An independent source.
    pub source: bool,
}
impl PartPower {
    /// Does it take more than it can get rid of?
    pub fn over(&self) -> bool {
        self.rating.is_some_and(|r| self.average > r)
    }
}

/// "0.25", "250 mW", "1/4W".
fn watts(text: &str) -> Option<f64> {
    let t = text.trim().trim_end_matches(['w', 'W']).trim();
    let v = match t.split_once('/') {
        Some((a, b)) => a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?,
        None => units::parse_component('R', t)?.0,
    };
    // "M" is mega for a resistor, and no part here takes a megawatt.
    (v.is_finite() && v > 0.0).then_some(v)
}
/// The rating of a part; an error when somebody wrote one that cannot be read.
fn rating(p: &Project, y: &Symbol) -> Result<Option<f64>, String> {
    let part = p.parts.get(&y.part);
    let field = |k: &str| {
        let own = y.fields.get(k).or_else(|| part?.fields.get(k));
        own.map(|t| t.trim()).filter(|t| !t.is_empty())
    };
    if let Some(t) = field("power") {
        let why = || {
            format!(
                "{}: its power \"{t}\" is not a number of watts such as 0.25W",
                y.designator
            )
        };
        return watts(t).map(Some).ok_or_else(why);
    }
    let words = field("value")
        .unwrap_or_default()
        .split_whitespace()
        .skip(1);
    Ok(words.filter(|w| w.ends_with(['W', 'w'])).find_map(watts))
}

/// Every simulated part of the project, the one that takes most first, and what is not known. The project is the one
/// that was simulated.
pub fn parts(p: &Project, d: &RunData) -> Result<(Vec<PartPower>, Vec<String>), String> {
    if !d.phase.is_empty() || ["noise", "spectrum", "transfer"].contains(&d.axis.as_str()) {
        return Err("Power needs an operating point, a transient or a DC sweep".into());
    }
    let p = &*p.expanded();
    let (nets, _) = cc_net::extract(p);
    let leads = p.leads();
    let mut net_of = HashMap::new();
    for net in &nets {
        for (_, pin) in &net.pins {
            let lead = leads.get(&pin.symbol).copied().unwrap_or(pin.symbol);
            let name = (!net.is_ground).then(|| format!("v({})", net.name.0.to_lowercase()));
            net_of.insert((lead, pin.pin.clone()), name);
        }
    }
    let (mut out, mut notes) = (BTreeMap::new(), Vec::new());
    for (id, y) in p.sheets.values().flat_map(|s| &s.symbols) {
        let simulated = p
            .parts
            .get(&y.part)
            .and_then(|q| Some((q, q.spice.as_ref()?)));
        let Some((part, model)) = simulated.filter(|_| leads.get(id).is_none_or(|l| l == id))
        else {
            continue;
        };
        let mut sum = vec![0.0; d.x.len().max(1)];
        let mut known = false;
        for pin in &part.pins {
            let name = format!("i({}.{})", y.designator, pin.number).to_lowercase();
            let Some(i) = d.vectors.get(&name) else {
                continue;
            };
            known = true;
            // Ground takes no part: its voltage is zero.
            let Some(Some(net)) = net_of.get(&(*id, pin.number.clone())) else {
                continue;
            };
            let Some(v) = d.vectors.get(net) else {
                continue;
            };
            for (s, (i, v)) in sum.iter_mut().zip(i.iter().zip(v)) {
                *s += i * v;
            }
        }
        if !known {
            continue;
        }
        let mean = match d.x.len() {
            0 | 1 => sum.first().copied(),
            _ if d.axis == "time" => {
                let ends = (d.x[0], d.x[d.x.len() - 1]);
                measure::time(&d.x, &sum, ends).map(|m| m.mean)
            }
            // Over a sweep a mean says nothing: the worst point counts.
            _ => sum
                .iter()
                .copied()
                .max_by(|a, b| a.abs().total_cmp(&b.abs())),
        };
        let rating = rating(p, y).unwrap_or_else(|e| {
            notes.push(e);
            None
        });
        let row = PartPower {
            part: y.designator.clone(),
            average: mean.unwrap_or_default(),
            peak: sum
                .iter()
                .copied()
                .fold(0.0, |a: f64, b| if b.abs() > a.abs() { b } else { a }),
            rating,
            source: "VI".contains(model.element.to_ascii_uppercase()),
        };
        out.insert(y.designator.clone(), row);
    }
    let mut out: Vec<_> = out.into_values().collect();
    out.sort_by(|a, b| b.average.total_cmp(&a.average));
    Ok((out, notes))
}
/// What reaches the parts of `load` of all that the sources give; none when no source gives anything.
pub fn efficiency(all: &[PartPower], load: &[String]) -> Option<f64> {
    let is = |q: &PartPower| load.iter().any(|l| l.eq_ignore_ascii_case(&q.part));
    let given: f64 = all
        .iter()
        .filter(|q| q.source && !is(q))
        .map(|q| -q.average)
        .filter(|v| *v > 0.0)
        .sum();
    let used: f64 = all.iter().filter(|q| is(q)).map(|q| q.average).sum();
    (given > 0.0).then_some(used / given)
}
