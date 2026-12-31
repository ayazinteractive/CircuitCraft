//! Numbers as an engineer types them: "10k", "4k7", "0.2mm", "2*1.27", "(1in - 2)/3".

/// Millimetres per unit.
const LENGTHS: [(&str, f64); 7] = [
    ("mm", 1.0),
    ("mil", 0.0254),
    ("in", 25.4),
    ("\"", 25.4),
    ("cm", 10.0),
    ("um", 0.001),
    ("µm", 0.001),
];
const PREFIXES: [(&str, f64); 10] = [
    ("Meg", 1e6),
    ("p", 1e-12),
    ("n", 1e-9),
    ("u", 1e-6),
    ("µ", 1e-6),
    ("m", 1e-3),
    ("k", 1e3),
    ("K", 1e3),
    ("M", 1e6),
    ("G", 1e9),
];
fn length(unit: &str) -> Option<f64> {
    LENGTHS.iter().find(|l| l.0 == unit).map(|l| l.1)
}
/// The value of `text` in `unit` ("mm", "mil", "Ω", ""). `None` if it is not a finite number.
pub fn parse(text: &str, unit: &str) -> Option<f64> {
    let mut p = Parser {
        rest: text.trim(),
        unit,
        depth: 0,
    };
    let v = p.sum()?;
    (p.rest.is_empty() && v.is_finite()).then_some(v)
}
struct Parser<'a> {
    rest: &'a str,
    unit: &'a str,
    depth: u8,
}
impl Parser<'_> {
    fn eat(&mut self, sign: char) -> bool {
        let rest = self.rest.trim_start();
        let hit = rest.strip_prefix(sign);
        self.rest = hit.unwrap_or(rest).trim_start();
        hit.is_some()
    }
    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        loop {
            if self.eat('+') {
                v += self.product()?;
            } else if self.eat('-') {
                v -= self.product()?;
            } else {
                return Some(v);
            }
        }
    }
    fn product(&mut self) -> Option<f64> {
        let mut v = self.value()?;
        loop {
            if self.eat('*') {
                v *= self.value()?;
            } else if self.eat('/') {
                v /= self.value()?;
            } else {
                return Some(v);
            }
        }
    }
    fn value(&mut self) -> Option<f64> {
        // The text comes from the user; a long row of brackets must not use up the stack.
        self.depth = self.depth.checked_add(1).filter(|d| *d < 60)?;
        let v = if self.eat('-') {
            -self.value()?
        } else if self.eat('(') {
            let v = self.sum()?;
            self.eat(')').then_some(v)?
        } else {
            self.number()?
        };
        self.depth -= 1;
        Some(v)
    }
    fn digits(&mut self) -> &str {
        let end = self
            .rest
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',')))
            .unwrap_or(self.rest.len());
        let (a, b) = self.rest.split_at(end);
        self.rest = b;
        a
    }
    fn number(&mut self) -> Option<f64> {
        let whole = self.digits().replace(',', ".");
        let v: f64 = whole.parse().ok()?;
        let after = self.rest.trim_start();
        let end = after
            .find(|c: char| !(c.is_alphabetic() || matches!(c, '"' | '%' | '°')))
            .unwrap_or(after.len());
        let (word, rest) = after.split_at(end);
        self.rest = rest;
        if word.is_empty() || word == self.unit {
            return Some(v);
        }
        if let Some(own) = length(self.unit) {
            return Some(v * length(word)? / own);
        }
        let (prefix, scale) = *PREFIXES.iter().find(|p| word.starts_with(p.0))?;
        let unit = word.get(prefix.len()..)?;
        if !(unit.is_empty() || unit == self.unit) {
            return None;
        }
        // "4k7" is 4.7k.
        let decimals = self.digits().to_owned();
        if decimals.is_empty() {
            return Some(v * scale);
        }
        if whole.contains('.') || !unit.is_empty() {
            return None;
        }
        Some(format!("{whole}.{decimals}").parse::<f64>().ok()? * scale)
    }
}
/// The shortest text that reads back as the same value: "0.2" for lengths, "4.7k" with other units.
pub fn show(v: f64, unit: &str) -> String {
    let short = |v: f64| {
        let v = (v * 1e4).round() / 1e4;
        // No "-0".
        format!("{}", v + 0.0)
    };
    if v == 0.0 || unit.is_empty() || unit == "°" || unit == "%" || length(unit).is_some() {
        return short(v);
    }
    let scales = [
        (1e9, "G"),
        (1e6, "M"),
        (1e3, "k"),
        (1.0, ""),
        (1e-3, "m"),
        (1e-6, "u"),
        (1e-9, "n"),
        (1e-12, "p"),
    ];
    let (scale, prefix) = scales
        .into_iter()
        .find(|s| v.abs() >= s.0 * 0.99999)
        .unwrap_or((1e-12, "p"));
    format!("{}{prefix}", short(v / scale))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn engineering_notation_units_and_expressions() {
        for (text, unit, want) in [
            ("2*1.27", "mm", 2.54),
            ("0.2mm", "mm", 0.2),
            ("0.2 mm", "mil", 0.2 / 0.0254),
            ("(1in - 5.4) / 2", "mm", 10.0),
            ("1 + 2*-3", "", -5.0),
            ("0,25", "mm", 0.25),
            ("10k", "Ω", 10_000.0),
            ("10kΩ", "Ω", 10_000.0),
            ("4k7", "Ω", 4_700.0),
            ("100n", "F", 1e-7),
            ("1Meg", "Ω", 1e6),
        ] {
            let got = parse(text, unit).unwrap_or_else(|| panic!("{text}"));
            assert!((got - want).abs() <= want.abs() * 1e-9, "{text}: {got}");
        }
        for bad in ["", "abc", "1/0", "2*", "(1", "1)", "5kV", "1.2k3", "3 4"] {
            assert_eq!(parse(bad, "Ω"), None, "{bad}");
        }
        assert_eq!(parse(&"(".repeat(100_000), "mm"), None);
        // Not a length.
        assert_eq!(parse("10k", "mm"), None);
    }
    #[test]
    fn shown_numbers_read_back() {
        for (v, unit, want) in [
            (4_700.0, "Ω", "4.7k"),
            (1e-7, "F", "100n"),
            (0.2, "mm", "0.2"),
            (1000.0, "mm", "1000"),
            (-0.0, "mm", "0"),
        ] {
            assert_eq!(show(v, unit), want);
            assert!((parse(want, unit).unwrap() - v).abs() < 1e-12);
        }
    }
}
