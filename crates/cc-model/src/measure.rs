//! Measurements the user names and keeps in the project.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    /// At `at` on the axis, or at its end.
    Value,
    Min,
    Max,
    PeakToPeak,
    Average,
    Rms,
    Period,
    Frequency,
    RiseTime,
    FallTime,
    Overshoot,
    Gain,
    Bandwidth,
    LowerCorner,
    UpperCorner,
    UnityGain,
    GainMargin,
    PhaseMargin,
    Thd,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Measurement {
    pub name: String,
    pub kind: Measure,
    /// "v(out)", "i(R1.1)", a calculation of them, or a figure of the run such as "onoise_total".
    pub signal: String,
    /// Where on the axis `Value` is read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
    /// The part of the axis that counts; all of it when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<f64>,
}
