//! Parsing and writing of "10k", "4k7", "1mm", "50mil".
use crate::Nm;

/// Splits off the leading number (with exponent); for "4k7" the rest is "k7".
fn split_number(s: &str) -> Option<(f64, &str)> {
    let b = s.as_bytes();
    let digits = |mut i: usize| {
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let mut end = digits(usize::from(matches!(b.first(), Some(b'+' | b'-'))));
    if b.get(end) == Some(&b'.') {
        end = digits(end + 1);
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let start = end + 1 + usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
        let stop = digits(start);
        if stop > start {
            end = stop;
        }
    }
    let v: f64 = s[..end].parse().ok()?;
    v.is_finite().then_some((v, s[end..].trim_start()))
}

/// A number without a unit is in millimetres.
pub fn parse_length(s: &str) -> Option<Nm> {
    let (v, unit) = split_number(s.trim())?;
    let nm = match unit.to_ascii_lowercase().as_str() {
        "" | "mm" => 1e6,
        "nm" => 1.0,
        "um" | "µm" | "μm" => 1e3,
        "cm" => 1e7,
        "m" => 1e9,
        "mil" | "mils" | "th" => 25_400.0,
        "in" | "inch" | "\"" => 25_400_000.0,
        _ => return None,
    };
    let r = (v * nm).round();
    (r.abs() < i64::MAX as f64).then_some(Nm(r as i64))
}

fn is_unit(s: &str) -> bool {
    matches!(
        s.to_lowercase().as_str(),
        "" | "v" | "a" | "f" | "h" | "s" | "w" | "hz" | "ohm" | "ohms" | "r" | "ω"
    )
}

/// SPICE rule: "m" and "M" are milli, "Meg" is mega.
fn prefix(s: &str) -> Option<(i32, &str)> {
    if s.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("meg")) {
        return Some((6, &s[3..]));
    }
    let c = s.chars().next()?;
    let e = match c {
        'T' | 't' => 12,
        'G' | 'g' => 9,
        'k' | 'K' => 3,
        'm' | 'M' => -3,
        'u' | 'U' | 'µ' | 'μ' => -6,
        'n' | 'N' => -9,
        'p' | 'P' => -12,
        'f' | 'F' => -15,
        'R' | 'r' => 0,
        _ => return None,
    };
    Some((e, &s[c.len_utf8()..]))
}

/// "1F" is one farad; for femto write "1f", "1fF" or "1e-15".
pub fn parse_value(s: &str) -> Option<f64> {
    let s = s.trim();
    let (v, rest) = split_number(s)?;
    if rest != "f" && is_unit(rest) {
        return Some(v);
    }
    let (exp, tail) = prefix(rest)?;
    let n = tail.bytes().take_while(u8::is_ascii_digit).count();
    let number = &s[..s.len() - rest.len()];
    let number = number.trim_end();
    if !is_unit(&tail[n..]) || (n > 0 && number.contains(['.', 'e', 'E'])) {
        return None;
    }
    // Goes through text so that 100n is exactly 1e-7, without the rounding of a multiplication.
    if n > 0 {
        return format!("{number}.{}e{exp}", &tail[..n]).parse().ok();
    }
    if number.contains(['e', 'E']) {
        return Some(v * 10f64.powi(exp));
    }
    format!("{number}e{exp}").parse().ok()
}

/// At most four significant digits; `parse_value` reads the output back.
pub fn format_value(v: f64, unit: &str) -> String {
    const P: [(i32, &str); 10] = [
        (-15, "f"),
        (-12, "p"),
        (-9, "n"),
        (-6, "u"),
        (-3, "m"),
        (0, ""),
        (3, "k"),
        (6, "Meg"),
        (9, "G"),
        (12, "T"),
    ];
    if v == 0.0 || !v.is_finite() {
        return format!("{v}{unit}");
    }
    // Round first: 999.96 -> "1k", not "1000".
    let r: f64 = format!("{v:.3e}").parse().unwrap_or(v);
    let (e, p) = P
        .iter()
        .rev()
        .find(|(e, _)| r.abs() >= 10f64.powi(*e) * (1.0 - 1e-12))
        .copied()
        .unwrap_or(P[0]);
    let m: f64 = format!("{:.3e}", r / 10f64.powi(e)).parse().unwrap_or(r);
    format!("{m}{p}{unit}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn values() {
        for (s, v) in [
            ("10k", 1e4),
            ("4k7", 4700.0),
            ("4R7", 4.7),
            ("1Meg", 1e6),
            ("1M", 1e-3),
            ("1m", 1e-3),
            ("100n", 1e-7),
            ("100nF", 1e-7),
            ("1u", 1e-6),
            ("1µ", 1e-6),
            ("2.2e-6", 2.2e-6),
            ("5V", 5.0),
            ("1F", 1.0),
            ("10 kΩ", 1e4),
            ("-3.3", -3.3),
        ] {
            assert_eq!(parse_value(s), Some(v), "{s}");
        }
        for s in ["", "k", "abc", "1x", "1.2k3", "1kk", "nan", "inf"] {
            assert_eq!(parse_value(s), None, "{s}");
        }
    }
    #[test]
    fn lengths() {
        for (s, v) in [
            ("1mm", 1_000_000),
            ("50mil", 1_270_000),
            ("0.1\"", 2_540_000),
            ("1in", 25_400_000),
            ("0.25", 250_000),
        ] {
            assert_eq!(parse_length(s), Some(Nm(v)), "{s}");
        }
        assert_eq!(parse_length("1k"), None);
    }
    #[test]
    fn formats() {
        for (v, u, s) in [
            (1e4, "", "10k"),
            (4700.0, "Ω", "4.7kΩ"),
            (1e6, "", "1Meg"),
            (1e-7, "F", "100nF"),
            (1e-3, "A", "1mA"),
            (999.96, "", "1k"),
            (-2.5, "V", "-2.5V"),
            (0.0, "V", "0V"),
        ] {
            assert_eq!(format_value(v, u), s);
        }
    }
}
