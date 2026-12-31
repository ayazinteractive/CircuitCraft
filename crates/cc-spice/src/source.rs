//! Values of independent sources: "3V3", "DC 5 AC 1", "SIN(0 1 1k)".
use cc_geom::units::parse_component;

/// A value with plain numbers, which ngspice cannot misread, and the numbers in it that can be misunderstood.
pub(crate) type Read = (String, Vec<(String, f64)>);

pub(crate) fn source_value(element: char, text: &str) -> Option<Read> {
    let mut words = words(text)?.into_iter().peekable();
    let mut out: Vec<String> = Vec::new();
    let mut doubtful = Vec::new();
    // How many numbers the last keyword still takes.
    let mut room = 1;
    let mut open = false;
    while let Some(mut w) = words.next() {
        let lower = w.to_ascii_lowercase();
        let takes = match lower.as_str() {
            "dc" => Some(1),
            "ac" | "distof1" | "distof2" => Some(2),
            "sin" | "sine" | "pulse" | "pwl" | "exp" | "sffm" | "am" | "trnoise" | "trrandom" => {
                Some(usize::MAX)
            }
            "r" | "td" if words.next_if(|n| n == "=").is_some() => {
                w.push('=');
                Some(room)
            }
            _ => None,
        };
        if let Some(n) = takes {
            // "DC" without a number would be 0 V.
            if out.last().is_some_and(|l| l == "dc") {
                return None;
            }
            room = n;
            out.push(w.to_ascii_lowercase());
            continue;
        }
        match w.as_str() {
            "(" if !open && room == usize::MAX => open = true,
            ")" if open => open = false,
            "(" | ")" | "=" => return None,
            _ => {
                room = room.checked_sub(1)?;
                if !w.starts_with(['{', '\'']) {
                    // "5 V"
                    let joined = |n: &String| {
                        n.chars().all(char::is_alphabetic)
                            && parse_component(element, &format!("{w}{n}")).is_some()
                    };
                    if let Some(unit) = words.next_if(joined) {
                        w += &unit;
                    }
                    let (v, doubt) = parse_component(element, &w)?;
                    if doubt {
                        doubtful.push((w, v));
                    }
                    w = crate::number(v);
                }
            }
        }
        out.push(w);
    }
    // "230V AC" means an RMS value to people and 230 V DC to ngspice.
    if matches!(out.as_slice(), [n, ac] if ac == "ac" && n != "0e0") {
        return None;
    }
    let complete = !open && out.last().is_some_and(|l| l != "dc" && !l.ends_with('='));
    complete.then(|| (out.join(" "), doubtful))
}
/// Words, "(", ")", "=" and whole {expressions}. A comma separates only inside parentheses: "3,3" is a number.
fn words(text: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut open = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        let end = c.is_whitespace() || "()='{".contains(c) || (open && c == ',');
        if !end {
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
        match c {
            '{' | '\'' => {
                let close = if c == '{' { '}' } else { c };
                let mut inner = String::from(c);
                loop {
                    let c = chars.next().filter(|c| *c != '{')?;
                    inner.push(c);
                    if c == close {
                        break;
                    }
                }
                out.push(inner);
            }
            '(' | ')' | '=' => {
                open = c == '(' || (open && c == '=');
                out.push(c.into());
            }
            _ => {}
        }
    }
    out.extend((!word.is_empty()).then_some(word));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forms() {
        for (e, i, o) in [
            ('V', "5", "5"),
            ('V', "3V3", "3.3"),
            ('V', "3,3 V", "3.3"),
            ('V', "-12V", "-12"),
            ('V', "12VDC", "12"),
            ('V', "DC 5 AC", "dc 5 ac"),
            ('V', "0 AC", "0e0 ac"),
            ('I', "1m", "1m"),
            ('V', "0 AC 1 90", "0e0 ac 1 90"),
            ('V', "DC {x} AC 1", "dc {x} ac 1"),
            ('V', "SIN(0, 1, 1MHz)", "sin ( 0e0 1 1Meg )"),
            ('V', "sine 0 1 1k", "sine 0e0 1 1k"),
            ('V', "PWL(0,0 1ms,5) r=0", "pwl ( 0e0 0e0 1m 5 ) r= 0e0"),
        ] {
            assert_eq!(source_value(e, i).map(|x| x.0).as_deref(), Some(o), "{i}");
        }
        assert_eq!(source_value('V', "1M").unwrap().1, [("1M".into(), 1e-3)]);
        for bad in [
            "5 5",
            "230VAC",
            "230 VAC",
            "230V AC",
            "1,000",
            "1 000",
            "5 5%",
            "DC",
            "DC AC 1",
            "SIN(0 1",
            "SIN(0 x 1)",
            "5A",
            "PWL file=x",
            "{a",
            "5 (1)",
            "PWL(0 0) td=",
            "1F",
            "nan",
            "AC 1 2 3",
            "",
        ] {
            assert_eq!(source_value('V', bad), None, "{bad}");
        }
    }
}
