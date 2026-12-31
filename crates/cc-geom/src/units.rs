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

/// Digits with an optional point, exponent, prefix and unit, without spaces: "4k7", "R47", "4,7kΩ", "1e-6". The unit
/// letter `point` may stand for the decimal point. Gives the value, the prefix and whether a unit was written.
fn quantity(s: &str, units: &[&str], point: char) -> Option<(f64, String, bool)> {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let (mut whole, mut rest) = s.split_at(digits(s));
    let mut fraction = None;
    if let Some(r) = rest.strip_prefix(['.', ',']) {
        let (f, tail) = r.split_at(digits(r));
        // "1,000" is 1 in one country and 1000 in another.
        let zero = whole.bytes().all(|b| b == b'0');
        if rest.starts_with(',') && (f.is_empty() || whole.is_empty() || (f.len() == 3 && !zero)) {
            return None;
        }
        (fraction, rest) = (Some(f), tail);
    }
    if whole.is_empty() && fraction.is_none_or(str::is_empty) {
        // "R47"
        if !rest.to_lowercase().starts_with(point) || digits(rest.get(1..)?) == 0 {
            return None;
        }
        whole = "0";
    }
    let mut exponent: i32 = 0;
    if let Some(e) = rest.strip_prefix(['e', 'E']) {
        let sign = usize::from(e.starts_with(['+', '-']));
        let n = sign + digits(&e[sign..]);
        exponent = e[..n].parse().ok()?;
        rest = &e[n..];
        fraction = fraction.or(Some(""));
    }
    let is_unit = |u: &str| units.contains(&u.to_lowercase().as_str());
    // "1F" is a farad, "1f" is femto.
    let mut name = String::new();
    if !rest.is_empty() && (!is_unit(rest) || rest == "f") {
        let first = rest.chars().next()?;
        let (e, tail) = match first {
            'F' => return None,
            c if c.to_ascii_lowercase() == point => (0, &rest[1..]),
            'R' | 'r' => return None,
            _ => prefix(rest)?,
        };
        name = rest[..rest.len() - tail.len()].into();
        let n = digits(tail);
        if n > 0 {
            if fraction.is_some() {
                return None;
            }
            fraction = Some(&tail[..n]);
        } else if e == 0 {
            return None;
        }
        // Only "MHz" is mega for everybody.
        let mega = name == "M" && (point == 'r' || tail[n..].eq_ignore_ascii_case("hz"));
        exponent = exponent.checked_add(if mega { 6 } else { e })?;
        rest = &tail[n..];
        if !rest.is_empty() && !is_unit(rest) {
            return None;
        }
        if mega && point != 'r' {
            name.clear();
        }
    }
    let f = fraction.unwrap_or_default();
    // Through text, so that 100n is exactly 1e-7.
    let v: f64 = format!("{whole}.{f}e{exponent}").parse().ok()?;
    v.is_finite().then_some((v, name, !rest.is_empty()))
}

/// Tolerance, power, voltage or current rating, dielectric or package after the value of a part.
fn is_rating(w: &str) -> bool {
    let w = w.trim_start_matches('±').to_uppercase();
    let number = |s: &str| quantity(s, &[], '%').is_some_and(|q| q.1.is_empty());
    if let Some(n) = w.strip_suffix('%') {
        return number(n);
    }
    let fraction = w.strip_suffix('W').and_then(|n| n.split_once('/'));
    if let Some((a, b)) = fraction {
        return number(a) && number(b);
    }
    // "6V3" has its unit as the point. Upper case made "250mW" "250MW"; the size of a rating does not matter here.
    let units = ["w", "v", "vdc", "vac", "a"];
    if quantity(&w, &units, 'v').is_some_and(|q| q.2 || q.1 == "V") {
        return true;
    }
    let size = w
        .trim_start_matches(['R', 'C', 'L'])
        .trim_start_matches('_');
    matches!(
        w.as_str(),
        "X5R"
            | "X6S"
            | "X7R"
            | "X7S"
            | "X7T"
            | "X8R"
            | "Y5V"
            | "Z5U"
            | "C0G"
            | "COG"
            | "NP0"
            | "NPO"
    ) || matches!(
        size,
        "01005"
            | "0201"
            | "0402"
            | "0603"
            | "0805"
            | "1008"
            | "1206"
            | "1210"
            | "1812"
            | "2010"
            | "2220"
            | "2512"
    )
}

/// The value of an R, C or L, or one number of a source ('V', 'I'), written the way people write it: "4k7", "2R2",
/// "4,7k", "10 kΩ", "100n 50V X7R", "10k 1% 1/4W". `None` when any part of the text is not understood.
///
/// "M" is mega for a resistor and in "MHz", and milli elsewhere, as in SPICE; "f" is femto and "F" is farad. The flag
/// is set when the writer may have meant something else: "1M" outside a resistor, a resistor of "10m" (not "10mΩ"),
/// a resistor of "4E7", a capacitor of "1f", and a capacitor or an inductor of "100" without any unit.
pub fn parse_component(element: char, text: &str) -> Option<(f64, bool)> {
    let element = element.to_ascii_uppercase();
    let (units, point): (&[&str], char) = match element {
        'R' => (&["ohm", "ohms", "ω", "r"], 'r'),
        'C' => (&["f", "farad"], '\0'),
        'L' => (&["h", "henry"], '\0'),
        'V' => (&["v", "vdc", "s", "hz", "deg"], 'v'),
        'I' => (&["a", "adc", "s", "hz", "deg"], 'a'),
        _ => return None,
    };
    if matches!(element, 'V' | 'I') {
        let t = text.trim();
        let minus = t.starts_with('-');
        let (v, prefix, _) = quantity(t.strip_prefix(['+', '-']).unwrap_or(t), units, point)?;
        return Some((if minus { -v } else { v }, prefix == "M"));
    }
    let text = text.replace("+/-", "±").replace('±', " ±");
    let mut words: Vec<&str> = Vec::new();
    for w in text.split_whitespace() {
        match w.trim_matches([',', ';', '(', ')']) {
            "" => {}
            // "1/4W" and the first half of "1/4 W" stay whole.
            w if is_rating(w) || is_rating(&format!("{w}W")) => words.push(w),
            w => words.extend(w.split(['/', '_'])),
        }
    }
    let mut words = words.into_iter().peekable();
    let mut value = words.next()?.to_string();
    // "10 k ohm"
    let letters = |n: &&str| n.chars().all(char::is_alphabetic);
    while let Some(n) =
        words.next_if(|n| letters(n) && quantity(&format!("{value}{n}"), units, point).is_some())
    {
        value += n;
    }
    // "100E" is 100 Ω; "4E7" is an exponent here and 4.7 Ω to some.
    let ohm = value.strip_suffix('E').filter(|_| element == 'R');
    let (v, prefix, unit) = quantity(ohm.unwrap_or(&value), units, point)?;
    while let Some(w) = words.next() {
        // "50 V", "5 %"
        if !is_rating(w) && !is_rating(&format!("{w}{}", words.next()?)) {
            return None;
        }
    }
    let exponent = value
        .split_once('E')
        .is_some_and(|x| x.1.starts_with(|c: char| c.is_ascii_digit()));
    let doubt = match element {
        'R' => (prefix == "m" || exponent) && !unit,
        _ => prefix == "M" || !unit && (prefix == "f" || prefix.is_empty() && v >= 1.0),
    };
    Some((v, doubt))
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
    fn components() {
        for (e, s, v) in [
            ('R', "100 5%", 100.0),
            ('R', "4k7 1%", 4700.0),
            ('R', "330 0.25W", 330.0),
            ('R', "4,7k", 4700.0),
            ('R', "0,100", 0.1),
            ('R', "10k 1% 0.1W", 1e4),
            ('R', "10k ±5 % 1/4 W 0603", 1e4),
            ('R', "10k +/-5% 1/4W R_0805", 1e4),
            ('R', "10k±1%", 1e4),
            ('R', "10k+/-1%", 1e4),
            ('R', "10k_0402", 1e4),
            ('R', "10k_1%_0402", 1e4),
            ('R', "100E", 100.0),
            ('R', "1MEG", 1e6),
            ('R', "100E 5%", 100.0),
            ('R', "2R2", 2.2),
            ('R', "R47", 0.47),
            ('R', "0R", 0.0),
            ('R', "1M", 1e6),
            ('R', "2M2", 2.2e6),
            ('R', "1Meg", 1e6),
            ('R', "10 kΩ", 1e4),
            ('R', "10 k\u{2126}", 1e4),
            ('R', "10 k ohm", 1e4),
            ('R', "5mΩ", 5e-3),
            ('R', "1e3", 1e3),
            ('C', "100n 50V X7R", 1e-7),
            ('C', "100n/50V/X7R", 1e-7),
            ('C', "10 µF, 25 V", 1e-5),
            ('C', "4.7uF 6V3", 4.7e-6),
            ('C', "4u7", 4.7e-6),
            ('C', "100pf", 1e-10),
            ('C', "1F", 1.0),
            ('L', "10mH 2A", 1e-2),
            ('L', "4u7H 500mA", 4.7e-6),
            ('V', "-3V3", -3.3),
            ('V', "1MHz", 1e6),
            ('I', "20mA", 0.02),
            ('V', "12VDC", 12.0),
            ('I', "20mADC", 0.02),
        ] {
            assert_eq!(parse_component(e, s), Some((v, false)), "{e} {s}");
        }
        for (e, s, v) in [
            ('R', "10m", 0.01),
            ('R', "4E7", 4e7),
            ('C', "1M", 1e-3),
            ('L', "1MH", 1e-3),
            ('C', "1f", 1e-15),
            ('C', "100", 100.0),
            ('V', "1M", 1e-3),
        ] {
            assert_eq!(parse_component(e, s), Some((v, true)), "{e} {s}");
        }
        for (e, s) in [
            ('R', "1,000"),
            ('R', "1 000"),
            ('R', "1,000.5"),
            ('R', "1.000,5"),
            ('R', "10k 20k"),
            ('R', "10k_20k"),
            ('R', "4_7k"),
            ('R', "1_000"),
            ('R', "E"),
            ('C', "100E"),
            ('V', "230VAC"),
            ('R', "100 5"),
            ('R', "10nF"),
            ('R', "4k7k"),
            ('R', "4.7k5"),
            ('R', "-10k"),
            ('R', "10mil"),
            ('R', "DNP"),
            ('R', ""),
            ('R', "k"),
            ('R', "R"),
            ('R', "Ω"),
            ('R', "1e999"),
            ('R', "1e99999999999"),
            ('R', "nan"),
            ('R', "１k"),
            ('C', "10kΩ"),
            ('C', "10 V"),
            ('C', "4R7"),
            ('L', "1F"),
            ('V', "5A"),
            ('V', "1F"),
        ] {
            assert_eq!(parse_component(e, s), None, "{e} {s}");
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
