//! Reader for ngspice binary rawfiles.
use crate::RunData;
use std::collections::BTreeMap;

/// ngspice vector name → the names it is shown under and their sign; an empty list hides it.
pub(crate) type Names = BTreeMap<String, Vec<(String, f64)>>;

pub(crate) fn parse(bytes: &[u8], shown: &Names, plot: &str) -> Result<RunData, String> {
    const MARK: &[u8] = b"\nBinary:";
    let at = bytes
        .windows(MARK.len())
        .position(|w| w == MARK)
        .ok_or("result file has no binary section")?;
    // On Windows the line may end with "\r\n".
    let end = if bytes[at + MARK.len()..].starts_with(b"\r") {
        2
    } else {
        1
    };
    let header = String::from_utf8_lossy(&bytes[..at]);
    let body = bytes.get(at + MARK.len() + end..).unwrap_or_default();
    let field = |k: &str| {
        header
            .lines()
            .find_map(|l| l.strip_prefix(k))
            .map(str::trim)
            .unwrap_or("")
    };
    // A failed run leaves a plot of constants (boltz, pi).
    let found = field("Plotname:");
    if !found.contains(plot) {
        return Err(format!("expected a result of {plot}, ngspice gave {found}"));
    }
    let complex = field("Flags:").contains("complex");
    // Results without an axis.
    let op = ["Operating Point", "Integrated Noise", "Transfer Function"]
        .iter()
        .any(|p| found.contains(p));
    let spectrum = found.contains("Spectrum");
    let noise = found.contains("Noise");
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
        axis: match () {
            _ if found.contains("Transfer") => "transfer".into(),
            _ if op => "op".into(),
            _ if spectrum => "spectrum".into(),
            _ if noise => "noise".into(),
            _ => names[0].clone(),
        },
        ..Default::default()
    };
    if op {
        out.x = vec![0.0];
    } else {
        out.x = (0..np).map(|p| f(p * nv * width)).collect();
    }
    for (v, name) in names.iter().enumerate().skip(usize::from(!op)) {
        let own = match name.strip_suffix("#branch") {
            // These call everything a voltage.
            _ if !spectrum && (op || noise) && !found.contains("Operating") => {
                let inner = name.strip_prefix("v(").and_then(|n| n.strip_suffix(')'));
                inner.unwrap_or(name).to_string()
            }
            _ if !spectrum || name.contains('(') => name.clone(),
            // A spectrum has lost the kinds of its vectors, and with them "v()" and "i()".
            Some(n) => format!("i({n})"),
            None => format!("v({name})"),
        };
        if own.contains(crate::laplace::MARK) {
            continue;
        }
        let name = &own;
        let same = vec![(name.clone(), 1.0)];
        for (key, sign) in shown.get(name).unwrap_or(&same).clone() {
            let at = |p: usize| (p * nv + v) * width;
            if complex {
                let pt = |p| (sign * f(at(p)), sign * f(at(p) + 1));
                let (mag, ph) = (0..np)
                    .map(pt)
                    .map(|(re, im): (f64, f64)| (re.hypot(im), im.atan2(re).to_degrees()))
                    .unzip();
                out.vectors.insert(key.clone(), mag);
                if !spectrum {
                    out.phase.insert(key, ph);
                }
            } else {
                out.vectors
                    .insert(key, (0..np).map(|p| sign * f(at(p))).collect());
            }
        }
    }
    Ok(out)
}
