//! ngspice deck, process and results.
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
mod raw;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunData {
    pub axis: String,
    pub x: Vec<f64>,
    /// Keys are "v(net)" and "i(r1.1)"; magnitude for AC.
    pub vectors: BTreeMap<String, Vec<f64>>,
    /// AC only, in degrees.
    pub phase: BTreeMap<String, Vec<f64>>,
    pub log: Vec<String>,
}

/// Comment lines in the deck that carry pin names and skipped parts.
const PINS: &str = "* cc:pins ";
const SKIPPED: &str = "* cc:no-model ";

fn program() -> OsString {
    std::env::var_os("NGSPICE_PATH").unwrap_or_else(|| "ngspice".into())
}

pub fn version() -> Option<String> {
    let out = Command::new(program())
        .arg("-v")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let rest = text.split_once("ngspice-")?.1;
    let v: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    (!v.is_empty()).then_some(v)
}

fn finding(code: &str, message: String, at: Option<Pt>, subjects: Vec<Item>) -> Finding {
    Finding {
        code: code.into(),
        severity: Severity::Error,
        message,
        at,
        subjects,
    }
}

/// Can it be written as one word without breaking ngspice syntax?
fn is_word(s: &str) -> bool {
    !s.is_empty()
        && !s
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "()=,;$'\"{}[]".contains(c))
}

/// R/C/L value: in ngspice M means milli and "4k7" reads as 4k; both are fixed here.
fn passive_value(element: char, v: &str) -> String {
    let mut v: String = v.trim().replace(['µ', 'μ'], "u").replace(['Ω', 'Ω'], "");
    if element == 'C' {
        v = v.trim_end_matches('F').to_string();
    }
    v = v.replace(' ', "");
    let Some(i) = v.find(|c: char| !(c.is_ascii_digit() || c == '.')) else {
        return v;
    };
    let (num, rest) = v.split_at(i);
    let mut chars = rest.chars();
    let unit = chars.next().unwrap_or_default();
    let tail = chars.as_str();
    let unit = match unit {
        'M' if !tail.to_ascii_lowercase().starts_with("eg") => "Meg".to_string(),
        'R' => String::new(),
        c => c.to_string(),
    };
    if !tail.is_empty()
        && tail.chars().all(|c| c.is_ascii_digit())
        && !matches!(unit.as_str(), "e" | "E")
    {
        return format!("{num}.{tail}{unit}");
    }
    format!("{num}{unit}{tail}")
}

pub fn deck(p: &Project, a: &Analysis) -> Result<String, Vec<Finding>> {
    let (nets, _) = cc_net::extract(p);
    let mut errors = Vec::new();
    let mut node_of: BTreeMap<(SheetId, PinRef), String> = BTreeMap::new();
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for net in &nets {
        let raw = &net.name.0;
        let name = if net.is_ground { "0" } else { raw.as_str() };
        let lower = name.to_lowercase();
        // ngspice ignores case and treats "gnd" as ground: this would be a silent short.
        let clash = seen
            .insert(lower.clone(), name.into())
            .is_some_and(|o| o != name);
        if !is_word(name) || clash || (!net.is_ground && (lower == "gnd" || lower == "0")) {
            errors.push(finding(
                "spice.net_name",
                format!(
                    "Net name \"{raw}\" cannot be used in simulation or clashes with another net; rename it"
                ),
                None,
                vec![Item::Net(net.name.clone())],
            ));
        }
        for pin in &net.pins {
            node_of.insert(pin.clone(), name.into());
        }
    }

    let mut lines = Vec::new();
    let mut cards = BTreeSet::new();
    let mut names = BTreeSet::new();
    for (sid, sheet) in &p.sheets {
        for (id, s) in &sheet.symbols {
            let mut fail = |code: &str, m: String| {
                let subject = vec![Item::Symbol(*sid, *id)];
                errors.push(finding(code, m, Some(s.at), subject));
            };
            let d = &s.designator;
            let Some(part) = p.parts.get(&s.part) else {
                fail(
                    "spice.part",
                    format!("{d}: part is missing from the project"),
                );
                continue;
            };
            let Some(model) = &part.spice else {
                if part.prefix != "#PWR" {
                    lines.push(format!("{SKIPPED}{}", d.replace(char::is_control, " ")));
                }
                continue;
            };
            if model.nodes == ["0"] {
                continue;
            }
            let el = model.element.to_ascii_uppercase();
            let name = match d.chars().next() {
                Some(c) if c.eq_ignore_ascii_case(&el) => d.clone(),
                _ => format!("{el}{d}"),
            };
            if !is_word(d) || !el.is_ascii_alphabetic() || !names.insert(name.to_lowercase()) {
                fail(
                    "spice.designator",
                    format!("\"{d}\": designator is invalid or used twice"),
                );
                continue;
            }
            let mut line = name.clone();
            let mut pins = Vec::new();
            for n in &model.nodes {
                let want = n.strip_prefix('@').unwrap_or(n);
                let node = if n == "0" {
                    Some("0")
                } else {
                    let pin = part
                        .pins
                        .iter()
                        .find(|p| p.number == want)
                        .or_else(|| part.pins.iter().find(|p| p.name == want));
                    let number = pin.map_or(want, |p| &p.number).to_string();
                    node_of
                        .get(&(
                            *sid,
                            PinRef {
                                symbol: *id,
                                pin: number,
                            },
                        ))
                        .map(String::as_str)
                };
                let Some(node) = node else {
                    fail("spice.pin", format!("{d}: pin {want} is not connected"));
                    continue;
                };
                line = format!("{line} {node}");
                pins.push(want.to_string());
            }
            let card = model
                .card
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty());
            if let Some(c) = card {
                cards.insert(c.to_string());
            }
            // The second word of a .model/.subckt card is the model name.
            let model_name = card.and_then(|c| c.split_whitespace().nth(1));
            let value = s
                .fields
                .get("value")
                .or_else(|| part.fields.get("value"))
                .map(|v| v.trim())
                .filter(|v| !v.is_empty());
            let value = match s.spice_override.as_deref().or(model_name).or(value) {
                Some(v) if v.contains(['\n', '\r']) => {
                    fail("spice.value", format!("{d}: value must be a single line"));
                    continue;
                }
                Some(v) if matches!(el, 'R' | 'C' | 'L') => passive_value(el, v),
                Some(v) => v.to_string(),
                None => {
                    fail("spice.value", format!("{d}: value is empty"));
                    continue;
                }
            };
            lines.push(format!("{line} {value}"));
            if pins.iter().all(|p| is_word(p)) {
                lines.push(format!("{PINS}{name} {d} {}", pins.join(" ")));
            }
        }
    }
    if names.is_empty() {
        errors.push(finding(
            "spice.empty",
            "Nothing to simulate; add a part with a simulation model".into(),
            None,
            vec![],
        ));
    } else if !nets.iter().any(|n| n.is_ground) {
        errors.push(finding(
            "spice.ground",
            "Schematic has no ground; add a GND symbol".into(),
            None,
            vec![],
        ));
    }
    let analysis = match a {
        Analysis::Op => ".op".into(),
        Analysis::Transient { step, stop, start } => format!(".tran {step:e} {stop:e} {start:e}"),
        Analysis::Ac {
            points_per_decade,
            from_hz,
            to_hz,
        } => format!(".ac dec {points_per_decade} {from_hz:e} {to_hz:e}"),
        Analysis::DcSweep {
            source,
            from,
            to,
            step,
        } => {
            if !names.contains(&source.to_lowercase()) {
                errors.push(finding(
                    "spice.source",
                    format!("Source \"{source}\" is not in the schematic"),
                    None,
                    vec![],
                ));
            }
            format!(".dc {source} {from:e} {to:e} {step:e}")
        }
    };
    if !errors.is_empty() {
        return Err(errors);
    }
    let mut out = vec!["* CircuitCraft".to_string()];
    out.extend(lines);
    out.extend(cards);
    out.extend([".options savecurrents".into(), analysis, ".end".into()]);
    let out = out.join("\n") + "\n";
    match forbidden(&out) {
        Some(l) => Err(vec![finding(
            "spice.forbidden",
            forbidden_message(l),
            None,
            vec![],
        )]),
        None => Ok(out),
    }
}

/// The deck describes a circuit; it must not give the simulator commands. "*#" lines are commands in ngspice too,
/// .include/.lib pull in unchecked files, and d_process starts a program.
fn forbidden(deck: &str) -> Option<&str> {
    deck.lines().map(str::trim).find(|l| {
        let l = l.to_ascii_lowercase();
        [
            ".control", ".shell", ".exec", ".system", ".inc", ".lib", "*#",
        ]
        .iter()
        .any(|k| l.starts_with(k))
            || l.contains("d_process")
    })
}
fn forbidden_message(line: &str) -> String {
    format!("Deck has a line that is not allowed: {line}")
}

pub fn run(deck: &str, cancel: &Cancel) -> Result<RunData, String> {
    if let Some(l) = forbidden(deck) {
        return Err(forbidden_message(l));
    }
    let dir = std::env::temp_dir().join(format!("circuitcraft-{}", String::from(SheetId::new())));
    fs::create_dir(&dir).map_err(|e| format!("Cannot create temporary folder: {e}"))?;
    let result = run_in(&dir, deck, cancel);
    let _ = fs::remove_dir_all(&dir);
    result
}

fn run_in(dir: &Path, deck: &str, cancel: &Cancel) -> Result<RunData, String> {
    let io = |e: std::io::Error| format!("Simulation file: {e}");
    let mut text = String::new();
    let mut pins = BTreeMap::new();
    let mut log = Vec::new();
    for line in deck.lines() {
        let word = line.trim().to_ascii_lowercase();
        if word == ".end" || word.starts_with(".print") || word.starts_with(".plot") {
            continue;
        }
        if let Some(rest) = line.strip_prefix(PINS) {
            let mut w = rest.split(' ').map(String::from);
            if let (Some(el), Some(part)) = (w.next(), w.next()) {
                pins.insert(el.to_lowercase(), (part, w.collect::<Vec<_>>()));
            }
        } else if let Some(d) = line.strip_prefix(SKIPPED) {
            log.push(format!("warning: {d} has no simulation model, skipped"));
        }
        text += line;
        text.push('\n');
    }
    // Without quit, -b mode runs the analysis a second time.
    text += ".control\nset filetype=binary\nrun\nwrite out.raw\nquit\n.endc\n.end\n";
    fs::write(dir.join("deck.cir"), text).map_err(io)?;
    // Output goes to a file: a full pipe cannot block the process.
    let out = fs::File::create(dir.join("log")).map_err(io)?;
    let err = out.try_clone().map_err(io)?;
    let mut child = Command::new(program())
        .args(["-b", "deck.cir"])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()
        .map_err(|e| format!("Cannot start ngspice: {e}"))?;
    let status = loop {
        let state = child.try_wait();
        if let Ok(Some(s)) = state {
            break s;
        }
        if cancel.is_cancelled() || state.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Simulation cancelled".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let text = String::from_utf8_lossy(&fs::read(dir.join("log")).map_err(io)?).into_owned();
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    log.extend(lines.take(200).map(String::from));
    let failed = |why: String| format!("{why}\n{}", log.join("\n"));
    if !status.success() {
        return Err(failed(format!("ngspice failed ({status})")));
    }
    let bytes =
        fs::read(dir.join("out.raw")).map_err(|_| failed("ngspice produced no result".into()))?;
    let mut data = raw::parse(&bytes, &pins).map_err(failed)?;
    data.log = log;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn near(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() < tol, "{a} != {b}");
    }
    #[test]
    fn divider_op() {
        let d = "t\nV1 in 0 5\nR1 in out 1k\n* cc:pins R1 R1 1 2\nR2 out 0 1k\n.options savecurrents\n.op\n.end\n";
        let r = run(d, &Cancel::default()).unwrap();
        near(r.vectors["v(out)"][0], 2.5, 1e-6);
        near(r.vectors["i(r1.1)"][0], 2.5e-3, 1e-8);
        near(r.vectors["i(r1.2)"][0], -2.5e-3, 1e-8);
        assert_eq!((r.axis.as_str(), r.x.len()), ("op", 1));
        assert!(version().is_some());
    }
    #[test]
    fn rc_transient() {
        let d =
            "t\nV1 in 0 PULSE(0 5 0 1n 1n 1 2)\nR1 in out 1k\nC1 out 0 1u\n.tran 10u 5m\n.end\n";
        let r = run(d, &Cancel::default()).unwrap();
        assert_eq!(r.axis, "time");
        for (t, v) in r.x.iter().zip(&r.vectors["v(out)"]) {
            near(*v, 5.0 * (1.0 - (-t / 1e-3).exp()), 5e-3);
        }
    }
    #[test]
    fn rc_ac_corner() {
        let f = 1.0 / (2.0 * std::f64::consts::PI * 1e-3);
        let d = format!("t\nV1 in 0 0 AC 1\nR1 in out 1k\nC1 out 0 1u\n.ac lin 1 {f} {f}\n.end\n");
        let r = run(&d, &Cancel::default()).unwrap();
        near(r.vectors["v(out)"][0], 0.5f64.sqrt(), 1e-6);
        near(r.phase["v(out)"][0], -45.0, 1e-4);
        near(r.x[0], f, 1e-3);
    }
    #[test]
    fn refuses_commands() {
        for l in [
            " .CONTROL",
            ".shell ls",
            ".exec x",
            ".system x",
            "*# shell ls",
            ".include /x",
        ] {
            assert!(
                run(&format!("t\n{l}\n.end"), &Cancel::default())
                    .unwrap_err()
                    .contains("not allowed")
            );
        }
    }
    #[test]
    fn cancel_kills() {
        let c = Cancel::default();
        let c2 = c.clone();
        let t = std::time::Instant::now();
        let h = std::thread::spawn(move || {
            run(
                "t\nV1 a 0 SIN(0 1 1k)\nR1 a 0 1k\n.tran 1u 100 0 1u\n.end\n",
                &c2,
            )
        });
        std::thread::sleep(Duration::from_millis(200));
        c.cancel();
        let e = h.join().unwrap().unwrap_err();
        assert!(e.contains("cancelled"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(2));
    }
    #[test]
    fn values() {
        for (e, i, o) in [
            ('R', "1M", "1Meg"),
            ('R', "4k7", "4.7k"),
            ('R', "4R7", "4.7"),
            ('R', "1Meg", "1Meg"),
            ('R', "1e3", "1e3"),
            ('C', "100nF", "100n"),
            ('C', "10 µF", "10u"),
            ('L', "10mH", "10mH"),
            ('R', "{x}", "{x}"),
        ] {
            assert_eq!(passive_value(e, i), o);
        }
    }
    #[test]
    fn sample_deck() {
        let p = samples::divider();
        // Nothing to test if the sample or cc-net is still empty.
        if cc_net::extract(&p).0.is_empty() {
            return;
        }
        let d = deck(&p, &Analysis::Op).unwrap();
        let r = run(&d, &Cancel::default()).unwrap();
        println!("{d}\n{:?}", r.vectors);
        assert!(r.vectors.keys().any(|k| k.starts_with("i(r1.")));
    }
}
