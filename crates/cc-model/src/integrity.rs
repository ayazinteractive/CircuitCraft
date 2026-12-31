//! What the user says about supplies and signals, for the power and signal integrity checks.
use crate::{FootprintId, NetName, Nm};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Integrity {
    /// Rise time of the fastest signals in nanoseconds; `None` is the default of the check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rise_ns: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub power: Vec<PowerNet>,
}
impl Integrity {
    pub fn is_empty(&self) -> bool {
        *self == Integrity::default()
    }
    /// The first value that the checks cannot work with: its name, and what is allowed.
    pub fn check(&self) -> Result<(), (&'static str, String)> {
        if let Some(r) = self.rise_ns {
            within("rise_ns", r, 0.001, 1000.0, "ns")?;
        }
        for (i, p) in self.power.iter().enumerate() {
            within("temperature", p.temperature, -100.0, 300.0, "°C")?;
            within("rise", p.rise, 2.0, 100.0, "°C")?;
            within("plating", p.plating.0 as f64, 1e3, 2e5, "nm")?;
            within("max_drop", p.max_drop.unwrap_or(0.0), 0.0, 1e6, "V")?;
            for t in &p.sources {
                within("volts", t.value, -1e6, 1e6, "V")?;
            }
            for t in &p.loads {
                within("amps", t.value, 0.0, 1e6, "A")?;
            }
            if p.sources.is_empty() || p.loads.is_empty() {
                let m = format!("net {} needs at least one source and one load", p.net.0);
                return Err(("sources", m));
            }
            if self.power[..i].iter().any(|o| o.net == p.net) {
                return Err(("net", format!("net {} is there twice", p.net.0)));
            }
        }
        Ok(())
    }
}
fn within(
    name: &'static str,
    v: f64,
    lo: f64,
    hi: f64,
    unit: &str,
) -> Result<(), (&'static str, String)> {
    if (lo..=hi).contains(&v) {
        return Ok(());
    }
    Err((name, format!("{name} must be between {lo} and {hi} {unit}")))
}
/// One net that carries a supply, or its return.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PowerNet {
    pub net: NetName,
    /// In volts.
    pub sources: Vec<Terminal>,
    /// In amperes.
    pub loads: Vec<Terminal>,
    /// Of the copper, in °C.
    pub temperature: f64,
    /// How much warmer than the board a track may get, in °C.
    pub rise: f64,
    /// Copper in the holes of vias.
    pub plating: Nm,
    /// Largest drop allowed, in volts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_drop: Option<f64>,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Terminal {
    pub footprint: FootprintId,
    pub pad: String,
    pub value: f64,
}
