//! ngspice deck, process and results.
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
pub mod models;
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

/// Comment lines in the deck: "<result name> <sign> <our name>" (no name: hide the result) and skipped parts.
const VECTOR: &str = "* cc:vector ";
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
    // ngspice turns every other character into "_".
    !s.is_empty()
        && s.is_ascii()
        && !s
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "()=,;$'\"{}[]".contains(c))
}

/// Net name as a node name; "." is left out because ngspice uses it for nodes inside subcircuits.
fn node_name(net: &str) -> String {
    net.chars()
        .map(|c| match c {
            '+' | '-' => c,
            c if c.is_ascii_alphanumeric() => c,
            _ => '_',
        })
        .collect()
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
    let mut lines = Vec::new();
    // ngspice ignores case and treats "gnd" as ground: this would be a silent short.
    let mut seen: HashSet<String> = HashSet::new();
    let mut taken: HashSet<String> = ["0".to_string(), "gnd".to_string()].into();
    // Names ngspice can take as they are go first, so nothing else takes them.
    let mut order: Vec<_> = nets.iter().collect();
    order.sort_by_key(|n| node_name(&n.name.0) != n.name.0);
    for net in order {
        let raw = net.name.0.replace(char::is_control, " ");
        let lower = raw.to_lowercase();
        let node = if net.is_ground {
            "0".to_string()
        } else {
            if raw.trim().is_empty() || lower == "gnd" || lower == "0" || !seen.insert(lower) {
                errors.push(finding(
                    "spice.net_name",
                    format!(
                        "Net name \"{raw}\" cannot be used in simulation or clashes with another net; rename it"
                    ),
                    None,
                    vec![Item::Net(net.name.clone())],
                ));
            }
            let node = cc_net::unique_name(&node_name(&raw), &mut taken);
            if node != raw {
                lines.push(format!("{VECTOR}v({node}) + v({raw})"));
            }
            node
        };
        for pin in &net.pins {
            node_of.insert(pin.clone(), node.clone());
        }
    }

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
            let lower = name.to_lowercase();
            // "vpin." is ours: the 0 V sources that measure pin currents.
            if !is_word(d)
                || !el.is_ascii_alphabetic()
                || lower.starts_with("vpin.")
                || !names.insert(lower.clone())
            {
                fail(
                    "spice.designator",
                    format!("\"{d}\": designator is invalid or used twice"),
                );
                continue;
            }
            // (pin number, net, node of the part)
            let mut pins: Vec<(String, String, String)> = Vec::new();
            let mut line = name.clone();
            for n in &model.nodes {
                if n == "0" {
                    line += " 0";
                    continue;
                }
                let want = n.strip_prefix('@').unwrap_or(n);
                let pin = part
                    .pins
                    .iter()
                    .find(|p| p.number == want)
                    .or_else(|| part.pins.iter().find(|p| p.name == want));
                let pin = pin.map_or(want, |p| &p.number).to_string();
                let node = match pins.iter().find(|p| p.0 == pin) {
                    Some(p) => p.2.clone(),
                    None => {
                        let at = PinRef {
                            symbol: *id,
                            pin: pin.clone(),
                        };
                        let Some(net) = node_of.get(&(*sid, at)) else {
                            fail("spice.pin", format!("{d}: pin {want} is not connected"));
                            continue;
                        };
                        // The second pin of a two-pin part needs no meter: its current is the opposite one.
                        let node = if pins.len() == 1 && model.nodes.len() == 2 {
                            net.clone()
                        } else {
                            format!("pin.{lower}.{}", pins.len())
                        };
                        pins.push((pin, net.clone(), node.clone()));
                        node
                    }
                };
                line = format!("{line} {node}");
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
            // A 0 V source in series with a pin measures the current into it. Device currents of ngspice are not
            // usable: they are zero in AC, inverted for PMOS and missing for subcircuits.
            lines.push(format!("{VECTOR}i({lower}) +"));
            for (i, (pin, net, node)) in pins.iter().enumerate() {
                let pin = pin.replace(char::is_control, " ");
                if net == node {
                    lines.push(format!("{VECTOR}i(vpin.{lower}.0) - i({d}.{pin})"));
                } else {
                    lines.push(format!("Vpin.{lower}.{i} {net} {node} 0"));
                    lines.push(format!("{VECTOR}i(vpin.{lower}.{i}) + i({d}.{pin})"));
                    lines.push(format!("{VECTOR}v({node}) +"));
                }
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
            // "SUP1" with a V model is called "VSUP1" in the deck.
            let source = source.trim().to_lowercase();
            let found = [source.clone(), format!("v{source}"), format!("i{source}")]
                .into_iter()
                .find(|n| names.contains(n));
            if found.is_none() {
                errors.push(finding(
                    "spice.source",
                    format!("Source \"{source}\" is not in the schematic"),
                    None,
                    vec![],
                ));
            }
            if ![*from, *to, *step].iter().all(|v| v.is_finite()) || *step == 0.0 {
                errors.push(finding(
                    "spice.sweep",
                    "DC sweep needs a start, an end and a step other than 0".into(),
                    None,
                    vec![],
                ));
            }
            // A step with the wrong sign gives no points at all.
            let step = step.abs().copysign(to - from);
            format!(".dc {} {from:e} {to:e} {step:e}", found.unwrap_or(source))
        }
    };
    if !errors.is_empty() {
        return Err(errors);
    }
    let mut out = vec!["* CircuitCraft".to_string()];
    out.extend(lines);
    out.extend(cards);
    out.extend([analysis, ".end".into()]);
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
    let mut names: raw::Names = BTreeMap::new();
    let mut log = Vec::new();
    for line in deck.lines() {
        let word = line.trim().to_ascii_lowercase();
        if word == ".end" || word.starts_with(".print") || word.starts_with(".plot") {
            continue;
        }
        if let Some(rest) = line.strip_prefix(VECTOR) {
            let mut w = rest.splitn(3, ' ');
            if let (Some(vector), Some(sign)) = (w.next(), w.next()) {
                let shown = names.entry(vector.to_lowercase()).or_default();
                let sign = if sign == "-" { -1.0 } else { 1.0 };
                shown.extend(w.next().map(|n| (n.to_lowercase(), sign)));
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
    let mut data = raw::parse(&bytes, &names).map_err(failed)?;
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
        let d = "t\nV1 in 0 5\nVm in a 0\nR1 a b_c 1k\nR2 b_c 0 1k\n\
                 * cc:vector i(vm) + i(R1.1)\n* cc:vector i(vm) - i(R1.2)\n* cc:vector v(b_c) + v(B/c)\n\
                 * cc:vector v(a) +\n.op\n.end\n";
        let r = run(d, &Cancel::default()).unwrap();
        near(r.vectors["v(b/c)"][0], 2.5, 1e-6);
        assert!(!r.vectors.contains_key("v(a)"));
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

    type Row<'a> = (&'a str, &'a str, &'a str, &'a [(&'a str, &'a str)]);
    /// Every pin gets a short labelled wire. Row: part, designator, value, (pin, net).
    fn circuit(rows: &[Row]) -> Project {
        let mut sheet = Sheet::default();
        let mut p = Project {
            root: SheetId(1),
            ..Project::default()
        };
        for (i, (part, designator, value, nets)) in rows.iter().enumerate() {
            let mut lib = samples::parts()
                .into_iter()
                .find(|x| x.name == part.replace("PMOS", "NMOS"))
                .unwrap();
            if *part == "PMOS" {
                let card = ".model PM PMOS(LEVEL=1 VTO=-2 KP=0.02)";
                lib.spice.as_mut().unwrap().card = Some(card.into());
            }
            let at = Pt::mm(100.0 * i as f64, 0.0);
            for (pin, net) in *nets {
                let q = at + lib.pins.iter().find(|x| x.number == *pin).unwrap().at;
                let wire = Wire {
                    path: vec![q, q + Pt::new(7, 7)],
                    from: None,
                    to: None,
                    net_name: Some(net.to_string()),
                };
                sheet.wires.insert(WireId(sheet.wires.len() as u128), wire);
            }
            let symbol = Symbol {
                part: samples::part_id(part),
                designator: designator.to_string(),
                at,
                rot: Angle(0),
                mirror: false,
                fields: BTreeMap::from([("value".into(), value.to_string())]),
                spice_override: None,
            };
            sheet.symbols.insert(SymbolId(i as u128), symbol);
            p.parts.insert(samples::part_id(part), lib);
        }
        p.sheets.insert(SheetId(1), sheet);
        p
    }
    fn solve(p: &Project, a: &Analysis) -> RunData {
        let d = deck(p, a).unwrap();
        run(&d, &Cancel::default()).unwrap_or_else(|e| panic!("{e}\n{d}"))
    }

    #[test]
    fn transistor_and_subcircuit_currents() {
        let p = circuit(&[
            ("V", "V1", "5", &[("1", "vcc"), ("2", "0")]),
            ("V", "V2", "3", &[("1", "g"), ("2", "0")]),
            ("R", "R1", "100k", &[("1", "vcc"), ("2", "b")]),
            ("R", "R2", "1k", &[("1", "vcc"), ("2", "c")]),
            ("2N3904", "Q1", "", &[("1", "b"), ("2", "0"), ("3", "c")]),
            (
                "2N3906",
                "Q2",
                "",
                &[("1", "pb"), ("2", "vcc"), ("3", "pc")],
            ),
            ("R", "R3", "100k", &[("1", "pb"), ("2", "0")]),
            ("R", "R4", "100", &[("1", "pc"), ("2", "0")]),
            ("NMOS", "M1", "", &[("1", "g"), ("2", "0"), ("3", "d")]),
            ("R", "R5", "1k", &[("1", "vcc"), ("2", "d")]),
            ("PMOS", "M2", "", &[("1", "0"), ("2", "vcc"), ("3", "pd")]),
            ("R", "R6", "1k", &[("1", "pd"), ("2", "0")]),
            (
                "OPAMP",
                "U1",
                "",
                &[("3", "g"), ("2", "o"), ("7", "vcc"), ("4", "0"), ("6", "o")],
            ),
            ("R", "R7", "1k", &[("1", "o"), ("2", "0")]),
            ("I", "I1", "1m", &[("1", "0"), ("2", "i")]),
            ("R", "R8", "1k", &[("1", "i"), ("2", "0")]),
        ]);
        let r = solve(&p, &Analysis::Op);
        let i = |k: &str| r.vectors[&format!("i({k})")][0];
        // The resistor on the same net gives the expected value and sign: the currents of a net add up to zero.
        for (pin, resistor) in [
            ("q1.1", "r1.2"),
            ("q1.3", "r2.2"),
            ("q2.1", "r3.1"),
            ("q2.3", "r4.1"),
            ("m1.3", "r5.2"),
            ("m2.3", "r6.1"),
            ("i1.2", "r8.1"),
        ] {
            assert!(i(resistor).abs() > 1e-5, "{resistor} carries no current");
            near(i(pin), -i(resistor), 1e-8);
        }
        for (d, positive) in [("q1", "3"), ("q2", "2"), ("m1", "3"), ("m2", "2")] {
            near(
                i(&format!("{d}.1")) + i(&format!("{d}.2")) + i(&format!("{d}.3")),
                0.0,
                1e-9,
            );
            assert!(
                i(&format!("{d}.{positive}")) > 1e-4,
                "{d} conducts from {positive}"
            );
        }
        near(i("r8.1"), 1e-3, 1e-9);
        near(i("u1.6") + i("u1.2"), -i("r7.1"), 1e-9);
        assert!(i("u1.6") < -2e-3, "the output delivers current");
        assert!(
            r.vectors.keys().all(|k| !k.contains("pin.")),
            "{:?}",
            r.vectors.keys()
        );
    }
    #[test]
    fn dc_sweep_and_signs() {
        let p = circuit(&[
            ("V", "V1", "5", &[("1", "vcc"), ("2", "0")]),
            ("V", "SUP", "0", &[("1", "g"), ("2", "0")]),
            ("NMOS", "M1", "", &[("1", "g"), ("2", "0"), ("3", "d")]),
            ("R", "R1", "1", &[("1", "vcc"), ("2", "d")]),
        ]);
        let sweep = |source: &str, step| Analysis::DcSweep {
            source: source.into(),
            from: 0.0,
            to: 3.0,
            step,
        };
        let r = solve(&p, &sweep("SUP", 0.5));
        assert_eq!(r.x, [0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0]);
        near(r.vectors["v(g)"][5], 2.5, 1e-9);
        // Level 1 in saturation: KP/2 (Vgs - VTO)^2 (1 + LAMBDA Vds).
        for (n, vgs) in [(0, 0.0), (5, 2.5), (6, 3.0f64)] {
            let vds = r.vectors["v(d)"][n];
            let id = 0.1 * (vgs - 2.1).max(0.0).powi(2) * (1.0 + 0.01 * vds);
            near(r.vectors["i(m1.3)"][n], id, 1e-6);
            near(r.vectors["i(m1.2)"][n], -id, 1e-6);
        }
        assert_eq!(solve(&p, &sweep("vsup", -0.5)).x.len(), 7);
        for (a, code) in [
            (sweep("SUP", 0.0), "spice.sweep"),
            (sweep("V9", 1.0), "spice.source"),
        ] {
            assert_eq!(deck(&p, &a).unwrap_err()[0].code, code);
        }
    }
    #[test]
    fn ac_currents() {
        let mut p = circuit(&[
            ("V", "V1", "0", &[("1", "in"), ("2", "0")]),
            ("R", "R1", "1k", &[("1", "in"), ("2", "out")]),
            ("C", "C1", "1u", &[("1", "out"), ("2", "0")]),
        ]);
        let s = p.sheets.get_mut(&SheetId(1)).unwrap();
        s.symbols.get_mut(&SymbolId(0)).unwrap().spice_override = Some("0 AC 1".into());
        let f = 1.0 / (2.0 * std::f64::consts::PI * 1e-3);
        let a = Analysis::Ac {
            points_per_decade: 1,
            from_hz: f,
            to_hz: f,
        };
        let r = solve(&p, &a);
        near(r.vectors["i(r1.1)"][0], 1e-3 * 0.5f64.sqrt(), 1e-9);
        near(r.phase["i(r1.1)"][0], 45.0, 1e-3);
        near(r.phase["i(c1.2)"][0], -135.0, 1e-3);
    }
    #[test]
    fn odd_net_names_survive() {
        let nets = [
            "Amp/out",
            "Amp_out",
            "Amp.out",
            "+5V",
            "my net",
            "çıkış",
            "xu1.y",
            "a=b",
        ];
        let mut rows: Vec<Row> = vec![];
        let names: Vec<_> = (0..nets.len()).map(|i| format!("R{i}")).collect();
        let pins: Vec<_> = (0..nets.len())
            .map(|i| {
                [
                    ("1", nets[i]),
                    ("2", nets.get(i + 1).copied().unwrap_or("0")),
                ]
            })
            .collect();
        for i in 0..nets.len() {
            rows.push(("R", &names[i], "1k", &pins[i]));
        }
        rows.push(("V", "V1", "8", &[("1", "Amp/out"), ("2", "0")]));
        let p = circuit(&rows);
        let r = solve(&p, &Analysis::Op);
        for (i, n) in nets.iter().enumerate() {
            near(
                r.vectors[&format!("v({})", n.to_lowercase())][0],
                8.0 - i as f64,
                1e-6,
            );
        }
        assert_eq!(
            r.vectors.keys().filter(|k| k.starts_with("v(")).count(),
            nets.len()
        );
        let d = deck(&p, &Analysis::Op).unwrap();
        assert!(
            d.contains("Vpin.r1.0 Amp_out ") && d.contains("Vpin.r0.0 Amp_out_2 "),
            "{d}"
        );
        // Names that differ only in case would share one result.
        let p = circuit(&[("V", "V1", "5", &[("1", "Out"), ("2", "out")])]);
        assert!(
            deck(&p, &Analysis::Op)
                .unwrap_err()
                .iter()
                .any(|f| f.code == "spice.net_name")
        );
    }
}
