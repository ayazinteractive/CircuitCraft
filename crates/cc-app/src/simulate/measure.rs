//! Numbers read off a trace. `x` never falls; a value that is not finite is a gap.
use cc_canvas::plot::sample;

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
    let (mut first, mut last, mut count) = (None, None, 0_u32);
    for w in p.windows(2) {
        if w[0].1 < level - margin {
            low = true;
        }
        if low && w[0].1 < level && w[1].1 >= level {
            at = Some(cross(w[0], w[1], level));
        }
        if low && w[1].1 > level + margin && at.is_some() {
            (first, last, low) = (first.or(at), at, false);
            count += 1;
        }
    }
    (count > 1).then(|| (last.zip(first)).map(|(b, a)| (b - a) / f64::from(count - 1)))?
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
}

/// `db` and `phase` over frequency. The margin has a meaning only for a loop gain, so it is given only
/// when the gain starts above 1 and then falls below it.
pub fn response(f: &[f64], db: &[f64], phase: &[f64], range: Range) -> Option<Response> {
    let p = window(f, db, range);
    let peak = p.iter().map(|q| q.1).fold(f64::NEG_INFINITY, f64::max);
    // The first of equally high points: rounding decides nothing on a flat curve.
    let (i, &(peak_at, _)) = p.iter().enumerate().find(|q| q.1.1 >= peak - 1e-6)?;
    let level = peak - 20.0 * std::f64::consts::SQRT_2.log10();
    // Straight between samples on the logarithmic axis.
    let at = |a: (f64, f64), b: (f64, f64), v| {
        10f64.powf(cross((a.0.log10(), a.1), (b.0.log10(), b.1), v))
    };
    let falls = |w: &&[(f64, f64)], v: f64| w[0].1 >= v && w[1].1 < v;
    let high = p.get(i..)?.windows(2).find(|w| falls(w, level));
    let low = p.get(..=i)?.windows(2).rev();
    let low = low.into_iter().find(|w| w[1].1 >= level && w[0].1 < level);
    let unity = p.windows(2).find(|w| falls(w, 0.0));
    let unity = unity
        .filter(|_| p.first().is_some_and(|q| q.1 > 1.0))
        .map(|w| at(w[0], w[1], 0.0));
    let margin = unity.and_then(|u| {
        // Without jumps of 360°, starting from the value nearest to 0.
        let mut turn = 0.0;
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
        Some((180.0 + sample(f, &whole, u)?, u))
    });
    Some(Response {
        peak,
        peak_at,
        low: low.map(|w| at(w[0], w[1], level)),
        high: high.map(|w| at(w[0], w[1], level)),
        margin,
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
    }
}
