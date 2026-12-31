//! A source as a form shows it: its DC and AC values and one waveform.
use crate::{expr, number, source::source_value};
use std::f64::consts::TAU;

/// Label, unit ("" is the unit of the source) and what a new one starts with.
pub type Field = (&'static str, &'static str, f64);
pub struct Shape {
    pub label: &'static str,
    word: &'static str,
    /// Empty: pairs of time and value.
    pub fields: &'static [Field],
}
pub const SHAPES: [Shape; 4] = [
    Shape {
        label: "Sine",
        word: "sin",
        fields: &[
            ("Offset", "", 0.0),
            ("Amplitude", "", 1.0),
            ("Frequency", "Hz", 1e3),
            ("Delay", "s", 0.0),
            ("Damping", "1/s", 0.0),
            ("Phase", "°", 0.0),
        ],
    },
    Shape {
        label: "Pulse",
        word: "pulse",
        fields: &[
            ("Low", "", 0.0),
            ("High", "", 5.0),
            ("Delay", "s", 0.0),
            ("Rise time", "s", 1e-8),
            ("Fall time", "s", 1e-8),
            ("Width", "s", 5e-4),
            ("Period", "s", 1e-3),
        ],
    },
    Shape {
        label: "Exponential",
        word: "exp",
        fields: &[
            ("Start", "", 0.0),
            ("Peak", "", 5.0),
            ("Rise delay", "s", 0.0),
            ("Rise constant", "s", 1e-4),
            ("Fall delay", "s", 1e-3),
            ("Fall constant", "s", 1e-4),
        ],
    },
    Shape {
        label: "Points",
        word: "pwl",
        fields: &[],
    },
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub dc: f64,
    /// Magnitude and phase in degrees, for an AC analysis.
    pub ac: Option<(f64, f64)>,
    /// Index into `SHAPES` and its numbers.
    pub wave: Option<(usize, Vec<f64>)>,
}
impl Source {
    /// `None` when the text is more than this form can hold, like an expression.
    pub fn parse(element: char, text: &str) -> Option<Source> {
        let (text, _) = source_value(element, text)?;
        let mut out = Source::default();
        let mut words = text.split_whitespace().peekable();
        let value = |w: &str| expr::number(w);
        while let Some(w) = words.next() {
            let mut numbers = |most: usize| {
                let mut v = Vec::new();
                words.next_if_eq(&"(");
                while let Some(n) = words.peek().and_then(|w| value(w)) {
                    v.push(n);
                    words.next();
                }
                words.next_if_eq(&")");
                (v.len() <= most).then_some(v)
            };
            match w {
                "dc" => out.dc = *numbers(1)?.first()?,
                "ac" => {
                    let v = numbers(2)?;
                    let get = |i: usize, or: f64| v.get(i).copied().unwrap_or(or);
                    out.ac = Some((get(0, 1.0), get(1, 0.0)));
                }
                _ if value(w).is_some() => out.dc = value(w)?,
                _ => {
                    let w = if w == "sine" { "sin" } else { w };
                    let i = SHAPES.iter().position(|s| s.word == w)?;
                    let fields = SHAPES[i].fields;
                    let mut v = numbers(if fields.is_empty() {
                        usize::MAX
                    } else {
                        fields.len()
                    })?;
                    // What is left out has a value that depends on the analysis; the form shows a usual one.
                    v.extend(fields.iter().skip(v.len()).map(|f| f.2));
                    if out.wave.is_some()
                        || (fields.is_empty() && (v.is_empty() || v.len() % 2 > 0))
                    {
                        return None;
                    }
                    out.wave = Some((i, v));
                }
            }
        }
        Some(out)
    }
    /// Is it a source ngspice can run? The reason if not.
    pub fn problem(&self) -> Option<&'static str> {
        let (i, v) = self.wave.as_ref()?;
        let at = |k: usize| v.get(k).copied().unwrap_or_default();
        match SHAPES.get(*i)?.word {
            _ if v.iter().any(|v| !v.is_finite()) => Some("Every field needs a number"),
            "sin" if at(2) <= 0.0 => Some("The frequency must be above zero"),
            "pulse" if at(3) <= 0.0 || at(4) <= 0.0 => {
                Some("Rise and fall time must be above zero")
            }
            "pulse" if at(6) < at(3) + at(4) + at(5) => {
                Some("The period must hold the rise time, the width and the fall time")
            }
            "exp" if at(3) <= 0.0 || at(5) <= 0.0 => Some("The constants must be above zero"),
            "exp" if at(4) < at(2) => Some("The fall must come after the rise"),
            "pwl"
                if v.len() < 2
                    || v.chunks(2)
                        .zip(v.chunks(2).skip(1))
                        .any(|(a, b)| b[0] <= a[0]) =>
            {
                Some("The times of the points must rise")
            }
            _ => None,
        }
    }
    pub fn text(&self) -> String {
        let mut out = Vec::new();
        let alone = self.ac.is_none() && self.wave.is_none();
        if alone || self.dc != 0.0 {
            out.push(if alone {
                number(self.dc)
            } else {
                format!("DC {}", number(self.dc))
            });
        }
        out.extend(self.ac.map(|(m, p)| match p {
            0.0 => format!("AC {}", number(m)),
            _ => format!("AC {} {}", number(m), number(p)),
        }));
        if let Some((s, v)) = self
            .wave
            .as_ref()
            .and_then(|w| Some((SHAPES.get(w.0)?, &w.1)))
        {
            let v: Vec<_> = v.iter().map(|v| number(*v)).collect();
            out.push(format!("{}({})", s.word.to_uppercase(), v.join(" ")));
        }
        out.join(" ").replace("0e0", "0")
    }
    /// The waveform at a time, for its picture.
    pub fn at(&self, t: f64) -> f64 {
        let Some((i, v)) = &self.wave else {
            return self.dc;
        };
        let g = |k: usize| v.get(k).copied().unwrap_or_default();
        match SHAPES.get(*i).map(|s| s.word) {
            Some("sin") => {
                let (t, phase) = ((t - g(3)).max(0.0), g(5).to_radians());
                g(0) + g(1) * (TAU * g(2) * t + phase).sin() * (-t * g(4)).exp()
            }
            Some("pulse") => {
                let t = t - g(2);
                let t = if t > 0.0 { t % g(6) } else { t };
                let up = (t / g(3)).clamp(0.0, 1.0);
                let down = ((t - g(3) - g(5)) / g(4)).clamp(0.0, 1.0);
                g(0) + (g(1) - g(0)) * (up - down)
            }
            Some("exp") => {
                let part = |from: f64, tau: f64| 1.0 - (-(t - from).max(0.0) / tau).exp();
                g(0) + (g(1) - g(0)) * (part(g(2), g(3)) - part(g(4), g(5)))
            }
            _ => {
                let (x, y): (Vec<_>, Vec<_>) =
                    v.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).unzip();
                let end = if x.first().is_some_and(|x| t < *x) {
                    y.first()
                } else {
                    y.last()
                };
                crate::measure::sample(&x, &y, t).unwrap_or(end.copied().unwrap_or_default())
            }
        }
    }
    /// How much time shows what the waveform is.
    pub fn span(&self) -> f64 {
        let Some((i, v)) = &self.wave else { return 1.0 };
        let g = |k: usize| v.get(k).copied().unwrap_or_default();
        let s = match SHAPES.get(*i).map(|s| s.word) {
            Some("sin") => g(3) + 2.0 / g(2),
            Some("pulse") => g(2) + 2.0 * g(6),
            Some("exp") => g(4) + 5.0 * g(5),
            _ => v.len().checked_sub(2).map_or(0.0, |k| g(k) * 1.1),
        };
        if s.is_finite() && s > 0.0 { s } else { 1.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_source_survives_the_form() {
        for (text, want) in [
            ("5", "5"),
            ("3V3", "3.3"),
            ("DC 5 AC 1", "DC 5 AC 1"),
            ("0 AC 1 90", "AC 1 90"),
            ("sine(0 1 1k)", "SIN(0 1 1k 0 0 0)"),
            ("AC 1 SIN(2.5, 1, 1MHz)", "AC 1 SIN(2.5 1 1Meg 0 0 0)"),
            ("PWL(0 0 1m 5)", "PWL(0 0 1m 5)"),
        ] {
            let s = Source::parse('V', text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!((s.text().as_str(), s.problem()), (want, None), "{text}");
            assert_eq!(Source::parse('V', want), Some(s), "{text}");
        }
        for no in [
            "{x}",
            "SFFM(0 1 1k 2 100)",
            "PWL(0 0 1m)",
            "PULSE(1 2 3 4 5 6 7 8)",
            "x",
            "",
        ] {
            assert_eq!(Source::parse('V', no), None, "{no}");
        }
        let bad = |t| Source::parse('V', t).unwrap().problem().is_some();
        assert!(bad("PULSE(0 5 0 0 0 1m 2m)") && bad("SIN(0 1 0)") && bad("PWL(1 0 1 5)"));
    }
    #[test]
    fn the_picture_is_what_ngspice_makes() {
        for text in [
            "SIN(1 2 1k 0.2m 300 30)",
            "PULSE(-1 4 0.1m 0.2m 0.3m 0.3m 1m)",
            "EXP(1 5 0.2m 0.1m 1m 0.2m)",
            "PWL(0.1m 1 0.5m 3 1m -2)",
        ] {
            let s = Source::parse('V', text).unwrap();
            let deck = format!(
                "t\nV1 a 0 {}\nR1 a 0 1k\n.tran 5u 2m 0 5u\n.end\n",
                s.text()
            );
            let r = crate::run(&deck, &Default::default()).unwrap();
            for (t, v) in r.x.iter().zip(&r.vectors["v(a)"]) {
                assert!(
                    (s.at(*t) - v).abs() < 1e-3,
                    "{text} at {t}: {} {v}",
                    s.at(*t)
                );
            }
        }
    }
}
