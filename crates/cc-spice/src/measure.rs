//! Numbers read off a trace. `x` never falls; a value that is not finite is a gap.
use crate::{Figure, RunData, expr::calculate};
use cc_model::{Analysis, Measure, Measurement};

/// Straight between the two samples around `c`; `None` outside the trace.
pub fn sample(x: &[f64], y: &[f64], c: f64) -> Option<f64> {
    let (first, last) = (*x.first()?, *x.last()?);
    // The solver adds steps up, so an end is off in its last digits.
    let near = 1e-9 * (last - first).abs();
    let c = if c >= first - near && c <= last + near {
        c.clamp(first, last.max(first))
    } else {
        c
    };
    let i = x.partition_point(|v| *v < c);
    let (x1, y1) = (*x.get(i)?, *y.get(i)?);
    if x1 == c {
        return Some(y1);
    }
    let (x0, y0) = (*x.get(i.checked_sub(1)?)?, *y.get(i - 1)?);
    Some(y0 + (y1 - y0) * (c - x0) / (x1 - x0))
}

/// The axis of the results of an analysis; a DC sweep is named after its source.
pub fn axis_of(a: &Analysis) -> &'static str {
    match a {
        Analysis::Op => "op",
        Analysis::Transient { .. } => "time",
        Analysis::Ac { .. } => "frequency",
        Analysis::DcSweep { .. } => "sweep",
        Analysis::Noise { .. } => "noise",
        Analysis::TransferFunction { .. } => "transfer",
        Analysis::Fft { .. } => "spectrum",
    }
}
/// Can the results on this axis have the number at all? If not, the analysis it needs.
pub fn fits(m: &Measurement, axis: &str) -> Result<(), &'static str> {
    use Measure::*;
    let signal = m.signal.trim().to_lowercase();
    let figure = !signal.contains('(');
    let (ok, what) = match m.kind {
        _ if signal.starts_with("onoise")
            || signal.starts_with("inoise")
            || signal.starts_with("noise(") =>
        {
            (axis == "noise", "a noise analysis")
        }
        _ if figure => (axis == "transfer", "a transfer function analysis"),
        Period | Frequency | RiseTime | FallTime | Overshoot => {
            (axis == "time", "a transient analysis")
        }
        Thd => (axis == "spectrum", "a spectrum (FFT) analysis"),
        k if k >= Gain && k <= PhaseMargin => (axis.contains("freq"), "an AC analysis"),
        _ => (
            !matches!(axis, "noise" | "transfer"),
            "a voltage or a current as its result",
        ),
    };
    if ok { Ok(()) } else { Err(what) }
}

/// The number a measurement stands for in this run, or why there is none.
pub fn evaluate(d: &RunData, m: &Measurement) -> Result<Figure, String> {
    use Measure::*;
    let name = m.signal.trim().to_lowercase();
    fits(m, &d.axis).map_err(|what| format!("{}: this needs {what}", m.name))?;
    if let Some(f) = d.figures.get(&name) {
        return Ok(f.clone());
    }
    let need = |what: &str| {
        let kind = serde_json::to_value(m.kind).unwrap_or_default();
        let kind = kind.as_str().unwrap_or_default().replace('_', " ");
        format!("{}: {kind} needs {what}", m.name)
    };
    let (unit, y, phase) = calculate(d, &m.signal).map_err(|e| format!("{}: {e}", m.name))?;
    let (Some(&first), Some(&last)) = (d.x.first(), d.x.last()) else {
        return Err(need("a run with results"));
    };
    // A sweep may run down.
    let turned = first > last;
    let (x, y): (Vec<f64>, Vec<f64>) = if turned {
        d.x.iter().copied().zip(y).rev().unzip()
    } else {
        (d.x.clone(), y)
    };
    let ends = (first.min(last), first.max(last));
    let range = (
        m.from.unwrap_or(ends.0).max(ends.0),
        m.to.unwrap_or(ends.1).min(ends.1),
    );
    if range.0 > range.1 {
        return Err(need("a range that is inside the run"));
    }
    if m.kind == Thd {
        let d = distortion(&x, &y, m.at, &d.window).map_err(|e| need(&e))?;
        let note = d.note.map(String::from);
        return Ok(Figure {
            note,
            ..crate::figure(d.percent, "%")
        });
    }
    if m.kind >= Gain && m.kind <= PhaseMargin {
        let db: Vec<f64> = if unit == "dB" {
            y
        } else {
            y.iter().map(|v| 20.0 * v.log10()).collect()
        };
        let r = response(&x, &db, phase.as_deref().unwrap_or_default(), range)
            .ok_or_else(|| need("a signal that is not zero"))?;
        let falls = "a gain that falls by 3 dB inside the range";
        let loops = "the gain of a loop: above 1 at the start, then below it";
        let (v, unit, what) = match m.kind {
            Gain => (Some(r.peak), "dB", ""),
            Bandwidth => (r.high.map(|h| h - r.low.unwrap_or(0.0)), "Hz", falls),
            LowerCorner => (r.low, "Hz", falls),
            UpperCorner => (r.high, "Hz", falls),
            UnityGain => (r.unity, "Hz", loops),
            GainMargin => (
                r.gain_margin.map(|m| m.0),
                "dB",
                "a loop gain whose phase passes -180°",
            ),
            _ => (r.margin.map(|m| m.0), "°", loops),
        };
        let inverted =
            "The gain starts turned by 180°, so it is read as the loop gain with the other sign";
        let note = match m.kind {
            GainMargin | PhaseMargin => r.inverted.then_some(inverted),
            UnityGain => None,
            _ => r.doubt,
        };
        let figure = |v| Figure {
            note: note.map(String::from),
            ..crate::figure(v, unit)
        };
        return v.map(figure).ok_or_else(|| need(what));
    }
    if m.kind == Value {
        // Where the sweep ended.
        let at = m.at.unwrap_or(if d.down { first } else { last });
        let v = sample(&x, &y, at).filter(|v| v.is_finite());
        return v
            .map(|v| crate::figure(v, &unit))
            .ok_or_else(|| need("a position inside the run"));
    }
    let t = time(&x, &y, range).ok_or_else(|| need("a signal with values"))?;
    let (v, unit, what) = match m.kind {
        Min => (Some(t.min), &*unit, ""),
        Max => (Some(t.max), &*unit, ""),
        PeakToPeak => (Some(t.max - t.min), &*unit, ""),
        Average => (Some(t.mean), &*unit, ""),
        Rms => (Some(t.rms), &*unit, ""),
        Period => (t.period, "s", "at least two periods"),
        Frequency => (t.period.map(|p| 1.0 / p), "Hz", "at least two periods"),
        RiseTime => (t.rise, "s", "a complete rising edge"),
        FallTime => (t.fall, "s", "a complete falling edge"),
        _ => (t.overshoot, "%", "a step that settles at its top"),
    };
    v.map(|v| crate::figure(v, unit)).ok_or_else(|| need(what))
}

pub struct Distortion {
    pub percent: f64,
    /// The frequency of the fundamental.
    pub base: f64,
    /// Why the number may be off.
    pub note: Option<&'static str>,
}
/// Total harmonic distortion, from a spectrum. `known`: the fundamental, if it is not the strongest line. `window`: how
/// the spectrum was made; empty for none. The error is what is missing.
pub fn distortion(
    f: &[f64],
    y: &[f64],
    known: Option<f64>,
    window: &str,
) -> Result<Distortion, String> {
    let none = || "a fundamental wave".to_string();
    let get = |i: usize| y.get(i).copied().unwrap_or_default();
    let df = f.get(1).zip(f.first()).map(|(b, a)| b - a);
    let df = df.filter(|d| *d > 0.0).ok_or_else(none)?;
    // Down from the constant part. A window puts this much of it into the next line: Hanning, Hamming, Blackman and
    // flat top; anything else there is a wave of its own.
    let next = get(1) / get(0);
    let leaks = [1.0, 0.852, 1.19, 1.933].map(|r| (next / r - 1.0).abs() < 0.05);
    let from = usize::from(leaks.contains(&true));
    let rest = y.get(from..).unwrap_or_default();
    let foot = rest.windows(2).position(|w| w[1] >= w[0]);
    let foot = from + foot.ok_or_else(none)?;
    let at = match known {
        Some(k) => (k / df).round() as usize,
        None => (foot..y.len())
            .max_by(|a, b| y[*a].total_cmp(&y[*b]))
            .ok_or_else(none)?,
    };
    // A window spreads a line over at most five neighbours on each side.
    let half = (at / 2).min(5);
    let lobe = |middle: usize| {
        let from = middle.saturating_sub(half);
        let part = y.get(from..(middle + half + 1).min(y.len()));
        let part = part.unwrap_or_default().iter().enumerate();
        part.fold((0.0, 0.0), |(p, c), (i, v)| {
            (p + v * v, c + v * v * (from + i) as f64)
        })
    };
    let (power, center) = lobe(at);
    if at == 0 || power <= 0.0 {
        return Err(none());
    }
    let plain = matches!(window, "" | "none");
    // Below these the lines of the fundamental and of its harmonics run into each other.
    let least = match window {
        _ if plain => 1,
        "flattop" => 10,
        _ => 5,
    };
    if at < least {
        return Err(format!(
            "at least {least} periods in the time that is analysed with the window {window}, and there are about {at}; \
             simulate longer, or use the window none with whole periods"
        ));
    }
    let base = center / power;
    let harmonics = (2..=10).map(|k| (base * f64::from(k)).round() as usize);
    let rest: f64 = harmonics.filter(|k| *k < y.len()).map(|k| lobe(k).0).sum();
    let periods = known.map_or(base, |k| k / df);
    let parted = (periods - periods.round()).abs();
    // Without a window, whole periods leave nothing beside the line. Beside the first line is the first harmonic.
    let beside = get(at - 1).max(get(at + 1)) > 0.005 * get(at);
    let note = match () {
        _ if plain && known.is_none() && at == 1 => Some(
            "There is only one period, and this is right only if the time is exactly one; simulate more periods",
        ),
        _ if plain && (parted > 0.005 || (at > 1 && beside)) => Some(
            "The time does not hold whole periods, which reads as distortion; change the stop time, or use a window",
        ),
        _ if !plain && at < 10 && parted > 0.02 => Some(
            "Few periods, and not whole ones: up to 2 % of this can come from the window; simulate 10 periods or more",
        ),
        _ => None,
    };
    Ok(Distortion {
        percent: (rest / power).sqrt() * 100.0,
        base: base * df,
        note,
    })
}

pub type Range = (f64, f64);

/// The samples inside the range, with interpolated values at its two ends.
fn window(x: &[f64], y: &[f64], (a, b): Range) -> Vec<(f64, f64)> {
    let from = x.partition_point(|v| *v <= a);
    let to = x.partition_point(|v| *v < b).min(y.len());
    let ends = |c: f64| sample(x, y, c).map(|v| (c, v));
    let from = from.min(to);
    let inside = x[from..to].iter().zip(&y[from..to]).map(|(x, y)| (*x, *y));
    ends(a)
        .into_iter()
        .chain(inside)
        .chain(ends(b).filter(|_| b > a))
        .filter(|p| p.0.is_finite() && p.1.is_finite())
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Time {
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub rms: f64,
    /// Between the first and the last rising crossing of the middle level.
    pub period: Option<f64>,
    /// From 10 % to 90 % of the step.
    pub rise: Option<f64>,
    pub fall: Option<f64>,
    /// Percent of the step; only for a signal that settles at the top.
    pub overshoot: Option<f64>,
}

/// Mean and RMS are integrals over `x`, because the solver's steps are not equal.
pub fn time(x: &[f64], y: &[f64], range: Range) -> Option<Time> {
    let p = window(x, y, range);
    let (min, max) = p
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| {
            (a.min(p.1), b.max(p.1))
        });
    let first = p.first()?;
    let (mut area, mut square, mut span) = (0.0, 0.0, 0.0);
    for w in p.windows(2) {
        let (d, a, b) = (w[1].0 - w[0].0, w[0].1, w[1].1);
        span += d;
        area += d * (a + b) / 2.0;
        square += d * (a * a + a * b + b * b) / 3.0;
    }
    let (mean, rms) = if span > 0.0 {
        (area / span, (square / span).sqrt())
    } else {
        (first.1, first.1.abs())
    };
    let mut out = Time {
        min,
        max,
        mean,
        rms,
        period: None,
        rise: None,
        fall: None,
        overshoot: None,
    };
    let height = max - min;
    // The last digits of a constant value are solver noise, not an edge.
    if span > 0.0 && height > 1e-9 * min.abs().max(max.abs()) {
        let top = settled(&p, max, -height);
        let base = settled(&p, min, height);
        let (hi, lo) = (top.unwrap_or(max), base.unwrap_or(min));
        out.period = period(&p, (min + max) / 2.0, height * 0.1);
        out.rise = edge(p.iter().copied(), lo, hi);
        out.fall = edge(p.iter().map(|p| (p.0, -p.1)), -hi, -lo);
        out.overshoot = top
            .filter(|t| *t > lo)
            .map(|t| (max - t) / (t - lo) * 100.0);
    }
    Some(out)
}

/// The level the signal rests at in the half next to `end`; `step` is the signed way to the other end.
/// `None` when it does not rest there, like a sine or the start of an exponential.
fn settled(p: &[(f64, f64)], end: f64, step: f64) -> Option<f64> {
    // The finest histogram that still has a clear peak: a narrow bin holds less of the way to the level.
    [1000, 200, 50]
        .into_iter()
        .find_map(|bins| peak(p, end, step, bins))
}
fn peak(p: &[(f64, f64)], end: f64, step: f64, count: usize) -> Option<f64> {
    let mut bins = vec![(0.0, 0.0); count];
    let mut all = 0.0;
    for w in p.windows(2) {
        let (d, v) = (w[1].0 - w[0].0, (w[0].1 + w[1].1) / 2.0);
        let at = ((v - end) / step * 2.0 * count as f64) as usize;
        if let Some(b) = bins.get_mut(at) {
            *b = (b.0 + d, b.1 + d * v);
            all += d;
        }
    }
    // Two neighbours together, so a level on the border of a bin is not split.
    let pairs = bins.windows(2).map(|w| (w[0].0 + w[1].0, w[0].1 + w[1].1));
    let best = pairs.max_by(|a, b| a.0.total_cmp(&b.0))?;
    (best.0 > all * 0.3).then_some(best.1 / best.0)
}

fn cross(a: (f64, f64), b: (f64, f64), level: f64) -> f64 {
    a.0 + (b.0 - a.0) * (level - a.1) / (b.1 - a.1)
}

/// Time from 10 % to 90 % of the first complete rising edge.
fn edge(p: impl Iterator<Item = (f64, f64)>, lo: f64, hi: f64) -> Option<f64> {
    let (start, end) = (lo + (hi - lo) * 0.1, lo + (hi - lo) * 0.9);
    let mut from = None;
    let mut last: Option<(f64, f64)> = None;
    for q in p {
        if let Some(a) = last.filter(|a| a.1 < q.1) {
            if a.1 <= start && q.1 > start {
                from = Some(cross(a, q, start));
            }
            if a.1 < end && q.1 >= end && from.is_some() {
                return from.map(|f| cross(a, q, end) - f);
            }
        }
        last = Some(q);
    }
    None
}

/// `margin` around the level keeps noise from counting as a crossing.
fn period(p: &[(f64, f64)], level: f64, margin: f64) -> Option<f64> {
    let (mut low, mut at) = (false, None);
    // The samples before the rising crossings.
    let mut all: Vec<usize> = Vec::new();
    for (i, w) in p.windows(2).enumerate() {
        if w[0].1 < level - margin {
            low = true;
        }
        if low && w[0].1 < level && w[1].1 >= level {
            at = Some(i);
        }
        if low && w[1].1 > level + margin {
            all.extend(at.take());
            low = false;
        }
    }
    let crossing = |i: usize, level: f64| cross(p[i], p[i + 1], level);
    let mean = |t: &[f64]| Some((t.last()? - t.first()?) / (t.len().checked_sub(1)? as f64));
    // Of a wave that decays, a fixed level is met a little later in every period. The middle between the valley before
    // and the peak after a crossing is not, but both must be there as a whole.
    let own = all.iter().enumerate().filter_map(|(k, &i)| {
        let from = k.checked_sub(1).map_or(0, |k| all[k]);
        let to = all.get(k + 1).copied().unwrap_or(p.len() - 1);
        let low = (from..=i).min_by(|a, b| p[*a].1.total_cmp(&p[*b].1))?;
        let high = (i + 1..=to).max_by(|a, b| p[*a].1.total_cmp(&p[*b].1))?;
        let level = (p[low].1 + p[high].1) / 2.0;
        let j = (low..high).find(|j| p[*j].1 < level && p[j + 1].1 >= level)?;
        (low > 0 && high + 1 < p.len()).then(|| crossing(j, level))
    });
    let own: Vec<f64> = own.collect();
    let fixed: Vec<f64> = all.iter().map(|i| crossing(*i, level)).collect();
    let best = if own.len() > 1 { &own } else { &fixed };
    mean(best).filter(|_| best.len() > 1)
}

/// What a Bode plot is read for. Frequencies are in Hz, levels in dB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Response {
    pub peak: f64,
    pub peak_at: f64,
    /// 3 dB below the peak on its low and high side, if the range holds them.
    pub low: Option<f64>,
    pub high: Option<f64>,
    /// Phase margin in degrees and the frequency where the gain falls to 1.
    pub margin: Option<(f64, f64)>,
    /// Where the gain falls to 1.
    pub unity: Option<f64>,
    /// Gain margin in dB and the frequency where the phase passes -180°.
    pub gain_margin: Option<(f64, f64)>,
    /// The margins are those of the gain with the other sign.
    pub inverted: bool,
    /// Why the peak and the corners may be off.
    pub doubt: Option<&'static str>,
}

/// 1 / |H|² around a sample as a resonance has it: (a + b w + c w²) / wᵐ with w = f², which is exact for a low-pass,
/// a band-pass and a high-pass of second order (m = 0, 1, 2). `p` holds frequency and 1 / |H|².
struct Curve {
    /// The frequency of the middle sample.
    f: f64,
    m: i32,
    terms: [f64; 3],
}
impl Curve {
    fn at(&self, f: f64) -> f64 {
        let w = (f / self.f).powi(2);
        let [a, b, c] = self.terms;
        (a + (b + c * (w - 1.0)) * (w - 1.0)) / w.powi(self.m)
    }
    /// Through the samples `i` - 1, `i` and `i` + 1; the samples beside them choose the kind.
    fn new(p: &[(f64, f64)], i: usize) -> Option<Curve> {
        let near = p.get(i.checked_sub(1)?..i + 2)?;
        let wide = p.get(i.saturating_sub(2)..(i + 3).min(p.len()))?;
        let f = near[1].0;
        let kinds = [1, 0, 2].map(|m| {
            // Offset and value of the numerator.
            let [l, c, r] = [0, 1, 2].map(|k| {
                let w = (near[k].0 / f).powi(2);
                (w - 1.0, near[k].1 * w.powi(m))
            });
            let (d1, d2) = ((l.1 - c.1) / l.0, (r.1 - c.1) / r.0);
            let k = (d2 - d1) / (r.0 - l.0);
            let terms = [c.1, d1 - k * l.0, k];
            let curve = Curve { f, m, terms };
            let off: f64 = wide.iter().map(|q| (curve.at(q.0) / q.1 - 1.0).abs()).sum();
            (off, curve)
        });
        let best = kinds.into_iter().min_by(|a, b| a.0.total_cmp(&b.0))?;
        best.0.is_finite().then_some(best.1)
    }
    /// The lowest point between two frequencies.
    fn lowest(&self, (mut a, mut b): (f64, f64)) -> (f64, f64) {
        for _ in 0..100 {
            let (l, r) = (a + (b - a) / 3.0, b - (b - a) / 3.0);
            if self.at(l) < self.at(r) {
                b = r;
            } else {
                a = l;
            }
        }
        let f = (a + b) / 2.0;
        (f, self.at(f))
    }
    /// Where it passes `level` between a frequency below it and one above it.
    fn passes(&self, mut below: f64, mut above: f64, level: f64) -> f64 {
        for _ in 0..60 {
            let f = (below + above) / 2.0;
            if self.at(f) > level {
                above = f;
            } else {
                below = f;
            }
        }
        (below + above) / 2.0
    }
}

/// `db` and `phase` over frequency. The margin has a meaning only for a loop gain, so it is given only
/// when the gain starts above 1 and then falls below it.
pub fn response(f: &[f64], db: &[f64], phase: &[f64], range: Range) -> Option<Response> {
    let p = window(f, db, range);
    let mut peak = p.iter().map(|q| q.1).fold(f64::NEG_INFINITY, f64::max);
    // The first of equally high points: rounding decides nothing on a flat curve.
    let (i, &(mut peak_at, _)) = p.iter().enumerate().find(|q| q.1.1 >= peak - 1e-6)?;
    // Straight between samples on the logarithmic axis.
    let at = |a: (f64, f64), b: (f64, f64), v| {
        10f64.powf(cross((a.0.log10(), a.1), (b.0.log10(), b.1), v))
    };
    let falls = |w: &&[(f64, f64)], v: f64| w[0].1 >= v && w[1].1 < v;
    // 1 / |H|² against the highest sample: a sharp peak lies between the samples.
    let q: Vec<_> = p
        .iter()
        .map(|s| (s.0, 10f64.powf((peak - s.1) / 10.0)))
        .collect();
    let mut limit = 2.0;
    let mut doubt = None;
    let top = Curve::new(&q, i);
    if let Some(c) = &top {
        const FEW: &str = "The peak lies between two samples and is calculated from those around it; use more points \
            per decade";
        let (f, v) = c.lowest((q[i - 1].0, q[i + 1].0));
        if v > 0.0 && v < 1.0 - 1e-9 {
            peak -= 10.0 * v.log10();
            (peak_at, limit) = (f, 2.0 * v);
        }
        // A sharper peak than the samples can tell has no height here.
        doubt = (v < 0.89).then_some(FEW);
    }
    let level = peak - 10.0 * 2f64.log10();
    let top = top.filter(|_| limit < 2.0);
    // Away from the peak on one side: the first corner on that side.
    let corner = |side: &mut dyn Iterator<Item = usize>| {
        let mut last = i;
        for k in side {
            if q[k].1 > limit {
                let curve = Curve::new(&q, last);
                return Some(match (&top, curve) {
                    (Some(c), _) if last == i => c.passes(peak_at, q[k].0, limit),
                    (_, Some(c)) => c.passes(q[last].0, q[k].0, limit),
                    _ => at(p[last], p[k], level),
                });
            }
            last = k;
        }
        None
    };
    let high = corner(&mut (i + 1..q.len()));
    let low = corner(&mut (0..i).rev());
    let unity = p.windows(2).find(|w| falls(w, 0.0));
    let unity = unity
        .filter(|_| p.first().is_some_and(|q| q.1 > 1.0))
        .map(|w| at(w[0], w[1], 0.0));
    // Without jumps of 360°. Where it starts follows from the slope there: 90° for every 20 dB per decade. Half a turn
    // away from that is a gain measured with the other sign, as v(out)/v(in) of a loop that is cut open.
    let start = f.iter().zip(db).zip(phase);
    let mut start = start.filter(|((f, d), p)| **f > 0.0 && d.is_finite() && p.is_finite());
    let halves = start.next().zip(start.next()).map(|(a, b)| {
        let (((fa, da), pa), ((fb, db), _)) = (a, b);
        let slope = (db - da) / (fb / fa).log10();
        ((pa - slope / 20.0 * 90.0) / 180.0).round()
    });
    let halves = halves.filter(|h| h.is_finite()).unwrap_or_default();
    let mut turn = -180.0 * halves;
    let mut last: Option<f64> = None;
    let whole: Vec<f64> = phase
        .iter()
        .map(|v| {
            if let Some(l) = last.filter(|_| v.is_finite()) {
                turn -= ((v + turn - l) / 360.0).round() * 360.0;
            }
            let v = v + turn;
            last = Some(v).filter(|v| v.is_finite()).or(last);
            v
        })
        .collect();
    let margin = unity.and_then(|u| Some((180.0 + sample(f, &whole, u)?, u)));
    let turned = window(f, &whole, range);
    let turned = turned.windows(2).find(|w| falls(w, -180.0));
    let gain_margin = turned.filter(|_| unity.is_some()).and_then(|w| {
        let at = at(w[0], w[1], -180.0);
        Some((-sample(f, db, at)?, at))
    });
    Some(Response {
        peak,
        peak_at,
        low,
        high,
        margin,
        unity,
        gain_margin,
        inverted: halves % 2.0 != 0.0,
        doubt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;
    fn near(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} is not {b}");
    }
    fn trace(n: usize, end: f64, f: impl Fn(f64) -> f64) -> (Vec<f64>, Vec<f64>) {
        let x: Vec<f64> = (0..=n).map(|i| end * i as f64 / n as f64).collect();
        let y = x.iter().map(|x| f(*x)).collect();
        (x, y)
    }
    #[test]
    fn sine_with_offset() {
        // 1 kHz, 2 V, 0.5 V offset, ten periods.
        let (x, y) = trace(20_000, 0.01, |t| 0.5 + 2.0 * (2.0 * PI * 1e3 * t).sin());
        let m = time(&x, &y, (0.0, 0.01)).unwrap();
        near(m.min, -1.5, 1e-6);
        near(m.max, 2.5, 1e-6);
        near(m.mean, 0.5, 1e-6);
        near(m.rms, (0.25_f64 + 2.0).sqrt(), 1e-5);
        near(m.period.unwrap(), 1e-3, 1e-9);
        // 10 % to 90 % of a sine is 2 asin(0.8) of its phase.
        near(
            m.rise.unwrap(),
            2.0 * 0.8_f64.asin() / (2.0 * PI * 1e3),
            1e-8,
        );
        near(m.fall.unwrap(), m.rise.unwrap(), 1e-8);
        assert_eq!(m.overshoot, None);
        // A quarter period: the range cuts between samples.
        let q = time(&x, &y, (0.0, 0.25e-3)).unwrap();
        near(q.mean, 0.5 + 2.0 * 2.0 / PI, 1e-5);
        assert_eq!(q.period, None);
    }
    #[test]
    fn mean_does_not_depend_on_the_step() {
        // The solver takes small steps at the edge: 1 V for 1 s with many samples, then 0 V for 1 s with two.
        let mut x: Vec<f64> = (0..=1000).map(|i| f64::from(i) / 1000.0).collect();
        let mut y = vec![1.0; x.len()];
        x.extend([1.0, 2.0]);
        y.extend([0.0, 0.0]);
        let m = time(&x, &y, (0.0, 2.0)).unwrap();
        near(m.mean, 0.5, 1e-12);
        near(m.rms, 0.5_f64.sqrt(), 1e-12);
    }
    #[test]
    fn rc_step_rises_in_2_2_tau_without_overshoot() {
        let (x, y) = trace(20_000, 10e-3, |t| 5.0 * (1.0 - (-t / 1e-3).exp()));
        let m = time(&x, &y, (0.0, 10e-3)).unwrap();
        near(m.rise.unwrap(), 1e-3 * 9.0_f64.ln(), 5e-6);
        near(m.overshoot.unwrap(), 0.0, 0.1);
        assert_eq!((m.fall, m.period), (None, None));
    }
    #[test]
    fn second_order_step_overshoots() {
        let (z, w): (f64, f64) = (0.5, 1e4);
        let d = (1.0 - z * z).sqrt();
        let step =
            |t: f64| 1.0 - (-z * w * t).exp() * ((w * d * t).cos() + z / d * (w * d * t).sin());
        let (x, y) = trace(50_000, 5e-3, step);
        let m = time(&x, &y, (0.0, 5e-3)).unwrap();
        near(m.overshoot.unwrap(), 100.0 * (-PI * z / d).exp(), 0.05);
    }
    #[test]
    fn constant_and_empty_traces() {
        let (x, y) = trace(10, 1.0, |t| 3.3 + t * 1e-12);
        let m = time(&x, &y, (0.0, 1.0)).unwrap();
        assert_eq!((m.period, m.rise, m.overshoot), (None, None, None));
        near(m.rms, 3.3, 1e-9);
        assert_eq!(time(&[], &[], (0.0, 1.0)), None);
        assert_eq!(time(&[0.0, 1.0], &[f64::NAN; 2], (0.0, 1.0)), None);
    }
    fn sweep(h: impl Fn(f64) -> (f64, f64)) -> [Vec<f64>; 3] {
        let f: Vec<f64> = (0..=600)
            .map(|i| 10f64.powf(f64::from(i) / 100.0))
            .collect();
        let v: Vec<_> = f.iter().map(|f| h(*f)).collect();
        [
            f,
            v.iter().map(|v| 20.0 * v.0.log10()).collect(),
            v.iter().map(|v| v.1).collect(),
        ]
    }
    #[test]
    fn low_and_band_pass_corners() {
        let low = |f: f64| {
            let r = f / 1591.5;
            (1.0 / r.hypot(1.0), -r.atan().to_degrees())
        };
        let [f, db, ph] = sweep(low);
        let r = response(&f, &db, &ph, (1.0, 1e6)).unwrap();
        near(r.high.unwrap(), 1591.5, 1.0);
        // A passive filter has no gain to lose, so it has no phase margin.
        assert_eq!((r.low, r.margin), (None, None));
        // Quality 1: the corners are f0 (sqrt(1.25) ± 0.5).
        let [f, db, ph] = sweep(|f| (1.0 / (f / 1e3 - 1e3 / f).hypot(1.0), 0.0));
        let r = response(&f, &db, &ph, (1.0, 1e6)).unwrap();
        near(r.low.unwrap(), 1e3 * (1.25_f64.sqrt() - 0.5), 1.0);
        near(r.high.unwrap(), 1e3 * (1.25_f64.sqrt() + 0.5), 2.0);
        near(r.peak_at, 1e3, 1e-6);
    }
    #[test]
    fn phase_margin_of_a_two_pole_loop() {
        // 1000 / (1 + jf/10) / (1 + jf/10k), phase wrapped into ±180.
        let g = |f: f64| {
            let (a, b) = (f / 10.0, f / 1e4);
            let mag = 1000.0 / a.hypot(1.0) / b.hypot(1.0);
            (mag, -(a.atan() + b.atan()).to_degrees())
        };
        let [f, db, mut ph] = sweep(g);
        // Gain 1: (1 + a²)(1 + b²) = 1e6 with b = a / 1000.
        let s = 1e6_f64;
        let a2 = ((s + 1.0) * (s + 1.0) + 4.0 * s * (s - 1.0)).sqrt() - (s + 1.0);
        let unity = 10.0 * (a2 / 2.0).sqrt();
        let want = 180.0 + g(unity).1;
        ph.iter_mut()
            .for_each(|p| *p -= 360.0 * (*p / 360.0).round());
        let (m, at) = response(&f, &db, &ph, (1.0, 1e6)).unwrap().margin.unwrap();
        near(at, unity, 5.0);
        near(m, want, 0.05);
        assert_eq!(
            response(&f, &db, &ph, (1.0, 1e6)).unwrap().gain_margin,
            None
        );
    }
    #[test]
    fn gain_margin_of_a_three_pole_loop() {
        // 4 / (1 + jf/1k)³ turns by 180° at 1k sqrt(3), where it is 4 / 8.
        let [f, db, mut ph] = sweep(|f| {
            let r: f64 = f / 1e3;
            (4.0 / r.hypot(1.0).powi(3), -3.0 * r.atan().to_degrees())
        });
        ph.iter_mut()
            .for_each(|p| *p -= 360.0 * (*p / 360.0).round());
        let r = response(&f, &db, &ph, (1.0, 1e6)).unwrap();
        let (m, at) = r.gain_margin.unwrap();
        near(at, 1e3 * 3_f64.sqrt(), 2.0);
        near(m, 20.0 * 2_f64.log10(), 0.01);
        near(
            r.unity.unwrap(),
            1e3 * (4_f64.powf(2.0 / 3.0) - 1.0).sqrt(),
            2.0,
        );
    }
    /// A resonance with the sampling of a usual AC analysis: |H|² of a low-pass, a band-pass and a high-pass.
    #[test]
    fn a_resonance_between_the_samples() {
        for (q, shift) in [2.0, 5.0, 20.0, 50.0]
            .into_iter()
            .flat_map(|q| [0.0, 0.3, 0.5, 0.8].map(|s| (q, s)))
        {
            for kind in 0..3 {
                let f0 = 1e3 * 10f64.powf(shift / 20.0);
                let h = |f: f64| {
                    let r = f / f0;
                    r.powi(kind) / (1.0 - r * r).hypot(r / q)
                };
                let f: Vec<f64> = (0..=80)
                    .map(|i| 10f64.powf(1.0 + f64::from(i) / 20.0))
                    .collect();
                let db: Vec<f64> = f.iter().map(|f| 20.0 * h(*f).log10()).collect();
                let r = response(&f, &db, &[], (10.0, 1e5)).unwrap();
                // The same with a sample every 0.001 %.
                let n = 400_000;
                let fine: Vec<f64> = (0..n)
                    .map(|i| f0 * 0.1 * 100f64.powf(f64::from(i) / f64::from(n)))
                    .collect();
                let top = fine.iter().map(|f| h(*f)).fold(0.0, f64::max);
                let inside = |f: &&f64| h(**f) >= top / 2f64.sqrt();
                let low = fine.iter().find(inside).unwrap();
                let high = fine.iter().rfind(inside).unwrap();
                let width = high - low;
                near(r.peak, 20.0 * top.log10(), 0.01);
                near(r.high.unwrap() - r.low.unwrap(), width, 0.01 * width);
                // What the samples alone say.
                let seen = db.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                assert_eq!(
                    r.doubt.is_some(),
                    r.peak - seen > 0.51,
                    "{q} {shift} {kind}"
                );
            }
        }
    }
    #[test]
    fn an_inverted_loop_has_the_same_margins() {
        // 1000 / (1 + jf/10) / (1 + jf/1k)², and with an integrator or two in front.
        for poles in 0..3 {
            let phase = |f: f64| {
                let a = (f / 10.0).atan() + 2.0 * (f / 1e4).atan();
                -a.to_degrees() - 90.0 * f64::from(poles)
            };
            let gain = |f: f64| {
                let a = (f / 10.0).hypot(1.0) * (f / 1e4).hypot(1.0).powi(2);
                1000.0 / a / (f / 10.0).powi(poles)
            };
            let wrap = |p: f64| p - 360.0 * (p / 360.0).round();
            let [f, db, straight] = sweep(|f| (gain(f), wrap(phase(f))));
            let turned: Vec<f64> = f.iter().map(|f| wrap(phase(*f) + 180.0)).collect();
            let a = response(&f, &db, &straight, (1.0, 1e6)).unwrap();
            let b = response(&f, &db, &turned, (1.0, 1e6)).unwrap();
            let (m, at) = a.margin.unwrap();
            near(m, 180.0 + phase(at), 0.1);
            near(b.margin.unwrap().0, m, 1e-6);
            assert_eq!(
                a.gain_margin.map(|m| m.1.round()),
                b.gain_margin.map(|m| m.1.round())
            );
            assert!(!a.inverted && b.inverted, "{poles}");
        }
    }
    #[test]
    fn a_decaying_wave_keeps_its_period() {
        for (offset, phase) in [(0.0, 0.0), (3.0, 1.0), (-1.0, 4.0)] {
            let wave = |t: f64| offset + (-t * 200.0).exp() * (2.0 * PI * 1e3 * t + phase).sin();
            let (x, y) = trace(10_000, 6.3e-3, wave);
            let m = time(&x, &y, (0.0, 6.3e-3)).unwrap();
            near(m.period.unwrap(), 1e-3, 1e-7);
        }
        // An edge has one level, also at the ends of the trace.
        let square = |t: f64| f64::from(u8::from((t * 1e3).fract() >= 0.5));
        let (x, y) = trace(100_000, 2.2e-3, square);
        near(
            time(&x, &y, (0.0, 2.2e-3)).unwrap().period.unwrap(),
            1e-3,
            1e-7,
        );
    }
    #[test]
    fn the_ends_of_a_sweep_can_be_read() {
        let mut d = RunData {
            axis: "v-sweep".into(),
            // Three steps of 0.1 and the last digits they leave.
            x: vec![0.3, 0.199_999_999_999_999_98, 0.1, 1e-17],
            vectors: [("v(out)".to_string(), vec![3.0, 2.0, 1.0, 0.0])].into(),
            ..RunData::default()
        };
        let mut m = Measurement {
            name: "m".into(),
            kind: Measure::Value,
            signal: "v(out)".into(),
            at: None,
            from: None,
            to: None,
        };
        let value = |d: &RunData, m: &Measurement| evaluate(d, m).map(|f| f.value);
        // The end of a sweep that runs down is its last value, also when the app has turned it round.
        near(value(&d, &m).unwrap(), 0.0, 1e-9);
        for at in [0.0, 0.3, 0.300_000_000_000_000_04] {
            m.at = Some(at);
            near(value(&d, &m).unwrap(), at * 10.0, 1e-9);
        }
        m.at = Some(0.31);
        assert!(value(&d, &m).is_err());
        m.at = None;
        d.x.reverse();
        d.vectors.values_mut().for_each(|y| y.reverse());
        d.down = true;
        near(value(&d, &m).unwrap(), 0.0, 1e-9);
        d.down = false;
        near(value(&d, &m).unwrap(), 3.0, 1e-9);
    }
}
