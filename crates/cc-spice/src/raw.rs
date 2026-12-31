//! Reader for ngspice binary rawfiles.
use crate::RunData;
use std::collections::BTreeMap;

/// `pins`: lower-case element name → (part designator, pins in simulator order).
pub(crate) fn parse(
    bytes: &[u8],
    pins: &BTreeMap<String, (String, Vec<String>)>,
) -> Result<RunData, String> {
    const MARK: &[u8] = b"Binary:\n";
    let at = bytes
        .windows(MARK.len())
        .position(|w| w == MARK)
        .ok_or("result file has no binary section")?;
    let header = String::from_utf8_lossy(&bytes[..at]);
    let body = &bytes[at + MARK.len()..];
    let field = |k: &str| {
        header
            .lines()
            .find_map(|l| l.strip_prefix(k))
            .map(str::trim)
            .unwrap_or("")
    };
    let complex = field("Flags:").contains("complex");
    let op = field("Plotname:").contains("Operating Point");
    let count = |k| {
        field(k)
            .parse::<usize>()
            .map_err(|_| format!("result file has a bad header field: {k}"))
    };
    let (nv, np) = (count("No. Variables:")?, count("No. Points:")?);
    let names: Vec<String> = header
        .lines()
        .skip_while(|l| !l.starts_with("Variables:"))
        .skip(1)
        .filter_map(|l| l.split_whitespace().nth(1))
        .map(str::to_lowercase)
        .collect();
    if nv == 0 || np == 0 || names.len() != nv {
        return Err("result file is empty or has a bad header".into());
    }
    let width = if complex { 2 } else { 1 };
    let need = nv.checked_mul(np).and_then(|n| n.checked_mul(width * 8));
    if need.is_none_or(|n| body.len() < n) {
        return Err("result file is truncated".into());
    }
    let f = |i: usize| {
        let mut b = [0u8; 8];
        b.copy_from_slice(&body[i * 8..i * 8 + 8]);
        f64::from_le_bytes(b)
    };
    let mut out = RunData {
        axis: if op { "op".into() } else { names[0].clone() },
        ..Default::default()
    };
    if op {
        out.x = vec![0.0];
    } else {
        out.x = (0..np).map(|p| f(p * nv * width)).collect();
    }
    for (v, name) in names.iter().enumerate().skip(usize::from(!op)) {
        for (key, sign) in keys(name, pins) {
            let at = |p: usize| (p * nv + v) * width;
            if complex {
                let pt = |p| (sign * f(at(p)), sign * f(at(p) + 1));
                let (mag, ph) = (0..np)
                    .map(pt)
                    .map(|(re, im): (f64, f64)| (re.hypot(im), im.atan2(re).to_degrees()))
                    .unzip();
                out.vectors.insert(key.clone(), mag);
                out.phase.insert(key, ph);
            } else {
                out.vectors
                    .insert(key, (0..np).map(|p| sign * f(at(p))).collect());
            }
        }
    }
    Ok(out)
}

/// Turns an ngspice current name into "i(part.pin)" keys; sign: current from the pin into the part is positive.
fn keys(name: &str, pins: &BTreeMap<String, (String, Vec<String>)>) -> Vec<(String, f64)> {
    let same = || vec![(name.to_string(), 1.0)];
    let Some(inner) = name.strip_prefix("i(").and_then(|s| s.strip_suffix(')')) else {
        return same();
    };
    let (el, term) = match inner.strip_prefix('@').and_then(|s| s.strip_suffix(']')) {
        Some(s) => s.split_once('[').unwrap_or((s, "")),
        None => (inner, "i"),
    };
    let Some((part, p)) = pins.get(el) else {
        return same();
    };
    let key = |i: usize| p.get(i).map(|n| format!("i({part}.{n})").to_lowercase());
    let order: &[&str] = match el.chars().next() {
        Some('q') => &["ic", "ib", "ie", "is"],
        Some('m') => &["id", "ig", "is", "ib"],
        Some('j') => &["id", "ig", "is"],
        _ if matches!(term, "i" | "id") => {
            let ends = [(key(0), 1.0), (key(1), -1.0)];
            return ends
                .into_iter()
                .filter_map(|(k, s)| Some((k?, s)))
                .collect();
        }
        _ => return same(),
    };
    match order.iter().position(|t| *t == term).and_then(key) {
        Some(k) => vec![(k, 1.0)],
        None => same(),
    }
}
