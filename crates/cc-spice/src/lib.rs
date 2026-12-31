//! ngspice deck, process and results.
use cc_geom::units;
use cc_model::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Once;
mod check;
pub mod expr;
mod job;
mod laplace;
pub mod measure;
pub mod models;
mod names;
pub mod power;
mod raw;
mod source;
pub mod study;
mod trouble;
pub mod wave;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunData {
    pub axis: String,
    pub x: Vec<f64>,
    /// Keys are "v(net)" and "i(r1.1)"; magnitude for AC.
    pub vectors: BTreeMap<String, Vec<f64>>,
    /// The window of a spectrum.
    pub window: String,
    /// The samples were turned round, because the sweep ran down.
    pub down: bool,
    /// AC only, in degrees.
    pub phase: BTreeMap<String, Vec<f64>>,
    /// Results that are one number, such as "gain", "onoise_total" and "noise(r1)".
    pub figures: BTreeMap<String, Figure>,
    pub log: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Figure {
    pub value: f64,
    pub unit: String,
    /// Why the value may be off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What is changed about the solver; everything left out is ngspice's own choice.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// In °C.
    pub temperature: Option<f64>,
    pub reltol: Option<f64>,
    pub gmin: Option<f64>,
    pub method: Option<Method>,
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    Trapezoidal,
    Gear,
}
impl Settings {
    fn cards(&self) -> Result<Vec<String>, &'static str> {
        let within = |v: Option<f64>, a: f64, b: f64| v.is_none_or(|v| v >= a && v <= b);
        if !within(self.temperature, -273.0, 1000.0) {
            return Err("The temperature must be between -273 and 1000 °C");
        }
        if !within(self.reltol, 1e-9, 0.1) || !within(self.gmin, 1e-30, 1e-3) {
            return Err("reltol must be between 1e-9 and 0.1, and gmin between 1e-30 and 1e-3");
        }
        let method = self.method.map(|m| match m {
            Method::Trapezoidal => "trap",
            Method::Gear => "gear",
        });
        let all = [
            self.temperature.map(|v| format!(".temp {v:e}")),
            self.reltol.map(|v| format!(".options reltol={v:e}")),
            self.gmin.map(|v| format!(".options gmin={v:e}")),
            method.map(|m| format!(".options method={m}")),
        ];
        Ok(all.into_iter().flatten().collect())
    }
}
/// Windows for a spectrum; "none" is right when the span holds whole periods.
pub const WINDOWS: [&str; 5] = ["none", "hanning", "hamming", "blackman", "flattop"];

/// Comment lines in the deck: "<result name> <sign> <our name>" (no name: hide the result) skipped parts, and warnings.
const VECTOR: &str = "* cc:vector ";
const SKIPPED: &str = "* cc:no-model ";
const WARNING: &str = "* cc:warning ";
/// "<window> <start> <last sample> <step>": the spectrum of the transient is the result.
const SPECTRUM: &str = "* cc:spectrum ";

/// How to get ngspice on this system.
pub fn install() -> &'static str {
    if cfg!(windows) {
        "Download the 64-bit zip or 7z of ngspice from https://ngspice.sourceforge.io/download.html and unpack its folder \
         Spice64 to C:\\Spice64, or set NGSPICE_PATH to ngspice_con.exe in its folder bin."
    } else if cfg!(target_os = "macos") {
        "Install it with \"brew install ngspice\", or set NGSPICE_PATH to its program file."
    } else {
        "Install the package ngspice, for example with \"sudo apt install ngspice\", or set NGSPICE_PATH to its program file."
    }
}
/// The program files that may be ngspice, the best first. On Windows ngspice.exe opens a window, ngspice_con.exe does not.
fn candidates(windows: bool, path: &[PathBuf], usual: &[PathBuf]) -> Vec<PathBuf> {
    let names: &[&str] = if windows {
        &["ngspice_con.exe", "ngspice.exe"]
    } else {
        &["ngspice"]
    };
    // Chocolatey and Scoop put small programs into the PATH that start the real one, which then outlives them.
    let small = |p: &&PathBuf| {
        let p = p.to_string_lossy().to_lowercase().replace('\\', "/");
        let p = p.trim_end_matches('/');
        windows && (p.ends_with("chocolatey/bin") || p.ends_with("scoop/shims"))
    };
    let real = path.iter().filter(|p| !small(p));
    let folders: Vec<_> = real.chain(usual).chain(path.iter().filter(small)).collect();
    let of = |n: &&str| folders.iter().map(|f| f.join(n)).collect::<Vec<_>>();
    names.iter().flat_map(of).collect()
}
/// Where it is usually installed. A program started from the desktop of macOS has not the PATH of a terminal.
fn usual_folders() -> Vec<PathBuf> {
    if !cfg!(windows) {
        let all = [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/opt/local/bin",
            "/usr/bin",
        ];
        return all.map(PathBuf::from).into();
    }
    let bin = |p: PathBuf| p.join("Spice64").join("bin");
    let of = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut out = Vec::new();
    for root in [
        "SystemDrive",
        "ProgramFiles",
        "ProgramW6432",
        "LOCALAPPDATA",
        "USERPROFILE",
    ] {
        let Some(mut root) = of(root) else { continue };
        if root.as_os_str().len() == 2 {
            // "C:" alone is the current folder of the drive.
            root.push("\\");
        }
        out.extend([
            bin(root.clone()),
            bin(root.join("ngspice")),
            root.join("ngspice").join("bin"),
        ]);
    }
    out.extend(of("ChocolateyInstall").map(|p| bin(p.join("lib").join("ngspice").join("tools"))));
    let scoop =
        of("USERPROFILE").map(|p| p.join("scoop").join("apps").join("ngspice").join("current"));
    out.extend(scoop.into_iter().flat_map(|p| [p.join("bin"), bin(p)]));
    out
}
/// The ngspice of the package that `exe` is in: beside it on Windows, in the app on macOS, in `lib` on Linux.
fn bundled(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let name = if cfg!(windows) {
        "ngspice.exe"
    } else {
        "ngspice"
    };
    let all = [
        dir.join("ngspice"),
        dir.join("../Resources/ngspice"),
        dir.join("../lib/circuitcraft/ngspice"),
    ];
    let mut all = all.into_iter().map(|p| p.join("bin").join(name));
    all.find(|p| p.is_file())
}
fn program() -> OsString {
    if let Some(own) = std::env::var_os("NGSPICE_PATH").filter(|p| !p.is_empty()) {
        // Without the window, if that is there too.
        let quiet = Path::new(&own).with_file_name("ngspice_con.exe");
        let window = Path::new(&own).file_name();
        let window = window.is_some_and(|n| n.eq_ignore_ascii_case("ngspice.exe"));
        return if cfg!(windows) && window && quiet.is_file() {
            quiet.into()
        } else {
            own
        };
    }
    // The tested one first. The program may have been started through a link; on Windows the path without links starts
    // with \\?\, where ngspice cannot find its other files.
    let exe = std::env::current_exe().ok();
    let exe = exe.map(|p| match p.canonicalize() {
        Ok(real) if !cfg!(windows) => real,
        _ => p,
    });
    if let Some(own) = exe.as_deref().and_then(bundled) {
        return own.into();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path: Vec<_> = std::env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .collect();
    let all = candidates(cfg!(windows), &path, &usual_folders());
    let found = all.into_iter().find(|p| p.is_file());
    found.map_or_else(|| "ngspice".into(), Into::into)
}

/// ngspice without the settings of the user: no .spiceinit and none of the variables that change its folders.
fn ngspice() -> Command {
    let mut c = Command::new(program());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    c.env_clear().env("LC_ALL", "C").arg("-n");
    for k in ["PATH", "SYSTEMROOT"] {
        c.envs(std::env::var_os(k).map(|v| (k, v)));
    }
    c
}

/// The ngspice of our packages for macOS and Linux does not know its own place, and a path in its start file may not have
/// every character. So its code models are linked into the folder it runs in. Another ngspice is left as it is.
#[cfg(unix)]
fn link_code_models(c: &mut Command, dir: &Path) -> std::io::Result<()> {
    let from = Path::new(c.get_program()).parent();
    let from = from.map(|p| p.join("../code-models"));
    let Some(Ok(all)) = from.map(fs::read_dir) else {
        return Ok(());
    };
    let mut start = "* Loads the code models.\n".to_owned();
    for file in all.flatten() {
        std::os::unix::fs::symlink(file.path(), dir.join(file.file_name()))?;
        start += &format!("codemodel ./{}\n", file.file_name().to_string_lossy());
    }
    fs::write(dir.join("spinit"), start)?;
    c.env("SPICE_SCRIPTS", ".");
    Ok(())
}
#[cfg(not(unix))]
fn link_code_models(_: &mut Command, _: &Path) -> std::io::Result<()> {
    Ok(())
}

pub fn version() -> Option<String> {
    let out = ngspice().arg("-v").stdin(Stdio::null()).output().ok()?;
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
    let name: String = net
        .chars()
        .map(|c| match c {
            '+' | '-' => c,
            c if c.is_ascii_alphanumeric() => c,
            _ => '_',
        })
        .collect();
    if reserved(&name.to_ascii_lowercase()) {
        // Without "probe_int_" inside.
        format!("net_{}", name.replace('_', "-"))
    } else {
        name
    }
}
/// Names that ngspice has another use for: "temper" as a node destroys its memory, and the others are left out of the
/// results or written as something that is not a voltage.
fn reserved(name: &str) -> bool {
    const WORDS: [&str; 8] = [
        "temper",
        "time",
        "frequency",
        "speedcheck",
        "deltacheck",
        "lin-tstart",
        "lin-tstop",
        "lin-tstep",
    ];
    WORDS.contains(&name)
        || name.starts_with("onoise")
        || name.starts_with("inoise")
        || name.ends_with("-sweep")
        || name.contains("probe_int_")
}

/// Short and exact in the notation of ngspice: "4.7k", "1Meg".
fn number(v: f64) -> String {
    const P: [(i32, &str); 9] = [
        (9, "G"),
        (6, "Meg"),
        (3, "k"),
        (0, ""),
        (-3, "m"),
        (-6, "u"),
        (-9, "n"),
        (-12, "p"),
        (-15, "f"),
    ];
    let short = P.iter().find_map(|(e, p)| {
        let m = v / 10f64.powi(*e);
        let same = format!("{m}e{e}").parse() == Ok(v);
        (same && (1.0..1000.0).contains(&m.abs())).then(|| format!("{m}{p}"))
    });
    short.unwrap_or_else(|| format!("{v:e}"))
}

/// The value as ngspice must read it and what the user should know about it. In ngspice "4k7" is 4k and the "5" of
/// "100 5%" becomes a digit, so nothing that is not fully understood is passed on.
fn read_value(element: char, v: &str) -> Result<source::Read, &'static str> {
    let expression = v.len() > 2
        && v.starts_with('{')
        && v.find('}') == Some(v.len() - 1)
        && !v[1..].contains('{');
    let lower = v.to_ascii_lowercase();
    let rms = lower.ends_with("ac") || lower.ends_with("rms");
    let (got, help) = match element {
        _ if expression => return Ok((v.into(), vec![])),
        'V' | 'I' => (
            source::source_value(element, v),
            if rms {
                "SIN(0 325 50) for 230 V RMS at 50 Hz: an AC voltage needs its peak and its frequency"
            } else {
                "5, 3V3, 12 V, 20m, DC 5 AC 1, SIN(0 1 1k), PULSE(0 5 0 1n 1n 1m 2m), PWL(0 0 1m 5) or EXP(0 5 0 1m)"
            },
        ),
        'R' | 'C' | 'L' => (
            units::parse_component(element, v).map(|(n, doubt)| {
                let doubt = doubt.then(|| (v.to_string(), n));
                (number(n), doubt.into_iter().collect())
            }),
            match element {
                'R' => "330, 4k7, 2R2, 1M, 4.7 kΩ or 10k 1% 0.1W",
                'C' => "100n, 4u7, 10 µF or 100n 50V X7R",
                _ => "10u, 4u7, 10 mH or 10uH 20% 2A",
            },
        ),
        _ => return Ok((v.into(), vec![])),
    };
    got.ok_or(help)
}

/// Samples of a spectrum: a power of two, so that no version of ngspice adds zeros to them.
fn samples_of(step: f64, span: f64) -> f64 {
    (span / step).log2().ceil().clamp(4.0, 22.0).exp2()
}

/// More points than this fill the disk, not a chart.
const MAX_POINTS: f64 = 1e7;

fn analysis_error(a: &Analysis) -> Option<(&'static str, &'static str)> {
    let finite = |v: &[f64]| v.iter().all(|v| v.is_finite());
    let (ok, code, message) = match *a {
        Analysis::Op => return None,
        Analysis::Transient { step, stop, start } => (
            finite(&[step, stop, start])
                && step > 0.0
                && start >= 0.0
                && stop > start
                && stop / step <= MAX_POINTS,
            "spice.transient",
            "Transient analysis needs a step above 0, a start of 0 or later, a stop after the start and at most \
             10 million steps",
        ),
        Analysis::Ac {
            points_per_decade: n,
            from_hz,
            to_hz,
        } => (
            finite(&[from_hz, to_hz])
                && n > 0
                && from_hz > 0.0
                && to_hz >= from_hz
                && f64::from(n) * (to_hz / from_hz).log10() <= MAX_POINTS,
            "spice.ac",
            "AC analysis needs at least 1 point per decade, a start frequency above 0 Hz, an end frequency not \
             below it and at most 10 million points",
        ),
        Analysis::DcSweep { from, to, step, .. } => (
            finite(&[from, to, step]) && step != 0.0 && ((to - from) / step).abs() <= MAX_POINTS,
            "spice.sweep",
            "DC sweep needs a start, an end, a step other than 0 and at most 10 million points",
        ),
        Analysis::Noise {
            points_per_decade: n,
            from_hz,
            to_hz,
            ..
        } => (
            finite(&[from_hz, to_hz])
                && n > 0
                && from_hz > 0.0
                && to_hz > from_hz
                && f64::from(n) * (to_hz / from_hz).log10() <= MAX_POINTS,
            "spice.noise",
            "Noise analysis needs at least 1 point per decade, a start frequency above 0 Hz, an end frequency above \
             it and at most 10 million points",
        ),
        Analysis::TransferFunction { .. } => return None,
        Analysis::Fft {
            step,
            stop,
            start,
            ref window,
        } => (
            finite(&[step, stop, start])
                && step > 0.0
                && start >= 0.0
                && stop > start
                && (stop - start) / step <= 4e6
                && WINDOWS.contains(&window.as_str()),
            "spice.fft",
            "A spectrum needs a step above 0, a start of 0 or later, a stop after the start, at most 4 million steps \
             and one of the windows none, hanning, hamming, blackman and flattop",
        ),
    };
    (!ok).then_some((code, message))
}

/// "SUP1" with a V model is called "VSUP1" in the deck.
fn deck_names(source: &str) -> [String; 3] {
    let s = source.trim().to_lowercase();
    [s.clone(), format!("v{s}"), format!("i{s}")].map(|n| n.replace(char::is_whitespace, "_"))
}
/// The node of the net "out" or "v(out)".
fn output_node(nodes: &HashMap<String, String>, name: &str, errors: &mut Vec<Finding>) -> String {
    let n = name.trim().to_lowercase();
    let inner = n.strip_prefix("v(").and_then(|n| n.strip_suffix(')'));
    let found = nodes.get(&n).or_else(|| nodes.get(inner?.trim()));
    match found {
        Some(n) if n != "0" => n.clone(),
        _ => {
            let m = format!(
                "Output \"{}\" is not a net of the schematic, or it is ground",
                name.trim()
            );
            errors.push(finding("spice.output", m, None, vec![]));
            String::new()
        }
    }
}
pub fn deck(p: &Project, a: &Analysis) -> Result<String, Vec<Finding>> {
    deck_with(p, a, &Settings::default())
}
pub fn deck_with(p: &Project, a: &Analysis, set: &Settings) -> Result<String, Vec<Finding>> {
    let p = &*p.expanded();
    let (nets, _) = cc_net::extract(p);
    let mut errors = Vec::new();
    let leads = p.leads();
    let lead = |id: &SymbolId| leads.get(id).copied().unwrap_or(*id);
    let mut node_of: BTreeMap<(SymbolId, String), String> = BTreeMap::new();
    let mut lines = Vec::new();
    let mut notes = Vec::new();
    let mut nodes: HashMap<String, String> = HashMap::new();
    let noisy = match a {
        Analysis::Noise { source, .. } => deck_names(source),
        _ => Default::default(),
    };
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
        nodes.insert(net.name.0.to_lowercase(), node.clone());
        // Of a component in several units, the device stands under the first one.
        for (_, pin) in &net.pins {
            let key = (lead(&pin.symbol), pin.pin.clone());
            node_of.insert(key, node.clone());
        }
    }

    // Clean cards with the parts that use them, and the lines of those parts.
    let mut cards: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut users: Vec<(usize, String)> = Vec::new();
    let mut names = BTreeSet::new();
    for (sid, sheet) in &p.sheets {
        for (id, s) in sheet.symbols.iter().filter(|x| lead(x.0) == *x.0) {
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
                        let Some(net) = node_of.get(&(*id, pin.clone())) else {
                            // A pin without a net is on a unit that is not on any sheet.
                            let unit = part.pins.iter().find(|p| p.number == pin);
                            let why = match unit.filter(|p| s.unit > 0 && p.unit > 0) {
                                Some(p) => format!(
                                    "open, because unit {} is not placed",
                                    part.unit_title(p.unit)
                                ),
                                None => "not connected".into(),
                            };
                            fail("spice.pin", format!("{d}: pin {want} is {why}"));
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
            // Checked alone: in a card an analysis is not allowed.
            let card = match check::clean(model.card.as_deref().unwrap_or_default(), false) {
                Ok(lines) => {
                    if let Some(l) = models::loose(&lines) {
                        let d = d.replace(char::is_control, " ");
                        notes.push(format!(
                            "{WARNING}{d}: the line \"{l}\" of its model is a part of its own and joins the circuit"
                        ));
                    }
                    Some(lines.join("\n")).filter(|c| !c.is_empty())
                }
                Err(e) => {
                    fail("spice.forbidden", format!("{d}: {e}"));
                    continue;
                }
            };
            // The first definition is the model of the part.
            let model_name = card.as_deref().and_then(|c| {
                let first = |l: &&str| matches!(models::keyword(l).as_str(), ".model" | ".subckt");
                c.lines().find(first)?.split_whitespace().nth(1)
            });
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
                Some(v) if Some(v) == model_name => v.to_string(),
                Some(v) => match read_value(el, v) {
                    Ok((text, doubtful)) => {
                        let unit = match el {
                            'R' => "Ω",
                            'C' => "F",
                            'L' => "H",
                            _ => "",
                        };
                        let doubtful = doubtful.into_iter().map(|(was, n)| {
                            let n = units::format_value(n, unit);
                            let line = format!("{WARNING}{d}: \"{was}\" is read as {n}; write the unit if that is wrong");
                            line.replace(char::is_control, " ")
                        });
                        lines.extend(doubtful);
                        text
                    }
                    Err(help) => {
                        fail(
                            "spice.value",
                            format!(
                                "{d}: \"{v}\" is not a value the simulator can use; write it like {help}"
                            ),
                        );
                        continue;
                    }
                },
                None => {
                    fail("spice.value", format!("{d}: value is empty"));
                    continue;
                }
            };
            // The input of a noise analysis needs an AC value; how large does not matter.
            let mut value = value;
            if noisy.contains(&lower)
                && !value
                    .split_whitespace()
                    .any(|w| w.eq_ignore_ascii_case("ac"))
            {
                value += " ac 1";
            }
            if let Some(c) = card {
                cards.entry(c.clone()).or_default().push(d.clone());
                users.push((lines.len(), c));
            }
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
    let separated = names::separate(&cards).unwrap_or_else(|e| {
        errors.push(finding("spice.model", e, None, vec![]));
        names::Separated::default()
    });
    for (name, parts) in &separated.clashes {
        let m = format!(
            "The models of {parts} define the parameter or function {name} differently, and the simulator has one for \
             all; rename it or move it into the .subckt"
        );
        errors.push(finding("spice.model", m, None, vec![]));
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
    if let Some((code, message)) = analysis_error(a) {
        errors.push(finding(code, message.into(), None, vec![]));
    }
    let settings = set.cards().unwrap_or_else(|m| {
        errors.push(finding("spice.settings", m.into(), None, vec![]));
        Vec::new()
    });
    let mut source = |name: &str| {
        let found = deck_names(name).into_iter().find(|n| names.contains(n));
        found.unwrap_or_else(|| {
            let m = format!("Source \"{}\" is not in the schematic", name.trim());
            errors.push(finding("spice.source", m, None, vec![]));
            String::new()
        })
    };
    let analysis = match a {
        Analysis::Op => ".op".into(),
        Analysis::Transient { step, stop, start } => format!(".tran {step:e} {stop:e} {start:e}"),
        Analysis::Ac {
            points_per_decade,
            from_hz,
            to_hz,
        } => format!(".ac dec {points_per_decade} {from_hz:e} {to_hz:e}"),
        Analysis::DcSweep {
            source: name,
            from,
            to,
            step,
        } => {
            // A step with the wrong sign gives no points at all.
            let step = step.abs().copysign(to - from);
            format!(".dc {} {from:e} {to:e} {step:e}", source(name))
        }
        Analysis::Noise {
            output,
            source: name,
            points_per_decade: n,
            from_hz,
            to_hz,
        } => {
            let source = source(name);
            let out = output_node(&nodes, output, &mut errors);
            // The last number asks for the share of every part.
            format!(".noise v({out}) {source} dec {n} {from_hz:e} {to_hz:e} 1")
        }
        Analysis::TransferFunction {
            output,
            source: name,
        } => {
            let source = source(name);
            format!(
                ".tf v({}) {source}",
                output_node(&nodes, output, &mut errors)
            )
        }
        Analysis::Fft {
            step,
            stop,
            start,
            window,
        } => {
            let step = (stop - start) / samples_of(*step, stop - start);
            // Without the last point, which is the first one of the next period.
            let last = stop - step;
            lines.push(format!("{SPECTRUM}{window} {start:e} {last:e} {step:e}"));
            format!(".tran {step:e} {stop:e} {start:e} {step:e}")
        }
    };
    if !errors.is_empty() {
        return Err(errors);
    }
    for (i, card) in &users {
        if let (Some(line), Some(names)) = (lines.get_mut(*i), separated.names.get(card)) {
            *line = names::rename(line, names);
        }
    }
    let mut out = vec!["* CircuitCraft".to_string()];
    out.extend(lines);
    out.extend(notes);
    out.extend(separated.notes.iter().map(|n| format!("{WARNING}{n}")));
    out.extend(separated.names.iter().map(|(c, n)| names::rename(c, n)));
    out.extend(settings);
    out.extend([analysis, ".end".into()]);
    let out = out.join("\n") + "\n";
    match checked(&out) {
        Err(e) => Err(vec![finding("spice.forbidden", e, None, vec![])]),
        Ok(_) => Ok(out),
    }
}

/// What ngspice is given of a deck. The first line is the title; ngspice runs the whole file as commands after some
/// titles, so it is not passed on.
fn checked(deck: &str) -> Result<Vec<String>, String> {
    let is_end = |l: &&str| l.trim().eq_ignore_ascii_case(".end");
    let body = deck.lines().skip(1).take_while(|l| !is_end(l));
    check::clean(&body.collect::<Vec<_>>().join("\n"), true)
}

pub fn run(deck: &str, cancel: &Cancel) -> Result<RunData, String> {
    let cards = checked(deck)?;
    let plots: Vec<&str> = cards.iter().filter_map(|l| plot(l)).collect();
    let [plot] = plots[..] else {
        return Err("Deck must have exactly one analysis".into());
    };
    static OLD: Once = Once::new();
    OLD.call_once(|| job::sweep(&std::env::temp_dir()));
    let dir = job::Folder::new().map_err(|e| format!("Cannot create temporary folder: {e}"))?;
    run_in(&dir.path, deck, &cards, plot, cancel)
}

/// The impedance between two nets over frequency: magnitude and phase of "z(net)". `None`: against ground.
pub fn impedance(
    p: &Project,
    net: &str,
    against: Option<&str>,
    ac: &Analysis,
    set: &Settings,
    cancel: &Cancel,
) -> Result<RunData, String> {
    if !matches!(ac, Analysis::Ac { .. }) {
        return Err("An impedance needs an AC analysis".into());
    }
    let plain = deck_with(p, ac, set).map_err(|f| {
        let all: Vec<_> = f.into_iter().map(|f| f.message).collect();
        all.join("; ")
    })?;
    let (nets, _) = cc_net::extract(&p.expanded());
    // The result it is shown under, and the node in the deck.
    let find = |name: &str| {
        let n = name.trim().to_lowercase();
        let n = n
            .strip_prefix("v(")
            .and_then(|n| n.strip_suffix(')'))
            .unwrap_or(&n)
            .trim();
        let net = nets.iter().find(|q| q.name.0.to_lowercase() == n);
        let net = net.filter(|q| !q.is_ground);
        let net = net.ok_or_else(|| {
            format!(
                "\"{}\" is not a net of the schematic, or it is ground",
                name.trim()
            )
        })?;
        let shown = format!("v({})", net.name.0.replace(char::is_control, " "));
        let node = plain
            .lines()
            .filter_map(|l| l.strip_prefix(VECTOR))
            .find_map(|l| {
                let (node, rest) = l.split_once(' ')?;
                (rest.strip_prefix("+ ")? == shown)
                    .then(|| node.get(2..node.len() - 1).map(String::from))?
            });
        Ok::<_, String>((
            shown.to_lowercase(),
            node.unwrap_or_else(|| net.name.0.clone()),
        ))
    };
    let high = find(net)?;
    let low = against.map(find).transpose()?;
    if low.as_ref() == Some(&high) {
        return Err("The two nets of an impedance must differ".into());
    }
    // The circuit is linear here, so the change that 1 A makes is the impedance, whatever its own sources do.
    let from = low.as_ref().map_or("0", |l| l.1.as_str());
    let line = format!("\nI{}port {from} {} DC 0 AC 1\n.ac ", laplace::MARK, high.1);
    // At the start of a line: a net or a part may have it in its name.
    let with = plain.replacen("\n.ac ", &line, 1);
    let (idle, driven) = (run(&plain, cancel)?, run(&with, cancel)?);
    let voltage = |d: &RunData, i: usize| {
        let one = |name: &str| {
            let m = d
                .vectors
                .get(name)
                .and_then(|v| v.get(i))
                .copied()
                .unwrap_or(f64::NAN);
            let p = d
                .phase
                .get(name)
                .and_then(|v| v.get(i))
                .copied()
                .unwrap_or_default();
            (m * p.to_radians().cos(), m * p.to_radians().sin())
        };
        let (a, b) = (one(&high.0), low.as_ref().map_or((0.0, 0.0), |l| one(&l.0)));
        (a.0 - b.0, a.1 - b.1)
    };
    let z = (0..driven.x.len()).map(|i| {
        let (a, b) = (voltage(&driven, i), voltage(&idle, i));
        let (re, im) = (a.0 - b.0, a.1 - b.1);
        (re.hypot(im), im.atan2(re).to_degrees())
    });
    let (size, phase): (Vec<f64>, Vec<f64>) = z.unzip();
    let name = high.0.replacen('v', "z", 1);
    let first = size.first().copied().unwrap_or(f64::NAN);
    Ok(RunData {
        axis: driven.axis,
        x: driven.x,
        figures: BTreeMap::from([(name.clone(), figure(first, "Ω"))]),
        vectors: BTreeMap::from([(name.clone(), size)]),
        phase: BTreeMap::from([(name, phase)]),
        log: driven.log,
        ..RunData::default()
    })
}

/// The name ngspice gives the result of an analysis card.
fn plot(line: &str) -> Option<&'static str> {
    let word = line.split_ascii_whitespace().next()?;
    Some(match word.to_ascii_lowercase().as_str() {
        ".op" => "Operating Point",
        ".tran" => "Transient Analysis",
        ".ac" => "AC Analysis",
        ".dc" => "DC transfer characteristic",
        ".noise" => "Noise Spectral Density Curves",
        ".tf" => "Transfer Function",
        _ => return None,
    })
}

/// ngspice's own reason when the log says that the run failed; ngspice still ends without an error then.
fn failure(log: &str) -> Option<String> {
    const FAILED: [&str; 6] = [
        "simulation(s) aborted",
        "simulation aborted",
        "simulation interrupted",
        "no simulations run",
        "fatal error",
        // A part that is left out.
        "instance line, ignored",
    ];
    let lower = log.to_ascii_lowercase();
    let at = FAILED.iter().filter_map(|k| lower.find(k)).min()?;
    let end = lower[at..].find('\n').map_or(log.len(), |n| at + n);
    let lines: Vec<&str> = log[..end]
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    // "Error on line 3 or its substitute:", the line, what is wrong with it.
    let first = lines
        .iter()
        .position(|l| {
            let l = l.to_ascii_lowercase();
            l.starts_with("error") || l.starts_with("doanalyses")
        })
        .unwrap_or(lines.len().saturating_sub(2));
    let reason: Vec<&str> = lines.iter().skip(first).take(4).copied().collect();
    Some(reason.join(" "))
}

/// Commands from a request of ours: a known word and three numbers, nothing else gets in. Also the distance of two
/// frequencies in the result.
fn spectrum_script(request: &str) -> Option<(String, f64)> {
    let mut words = request.split(' ');
    let word = words.next()?;
    let window = WINDOWS.iter().find(|w| **w == word)?;
    let numbers: Vec<f64> = words.map_while(|w| w.parse().ok()).collect();
    let [start, stop, step] = numbers[..] else {
        return None;
    };
    numbers.iter().all(|n| n.is_finite()).then(|| {
        let script = format!(
            "let lin-tstart = {start:e}\nlet lin-tstop = {stop:e}\nlet lin-tstep = {step:e}\nlinearize\n\
             set specwindow={window}\nfft all\n"
        );
        let samples = ((stop - start) / step).round() + 1.0;
        (script, 1.0 / (samples * step))
    })
}
/// The frequencies of a spectrum. ngspice 45 divides by one interval less than there are samples, 1 in 8,000 too high.
fn spectrum_axis(x: &mut [f64], bin: f64) {
    let last = x.len().saturating_sub(1) as f64 * bin;
    if x.last().is_some_and(|f| (f / last - 1.0).abs() < 1e-2) {
        for (i, f) in x.iter_mut().enumerate() {
            *f = i as f64 * bin;
        }
    }
}
/// Is the input of a noise or a transfer analysis a current source?
fn from_current(cards: &[String]) -> bool {
    let card = cards.iter().find(|c| plot(c).is_some());
    card.and_then(|c| c.split_whitespace().nth(2))
        .is_some_and(|n| n.starts_with(['i', 'I']))
}
fn figure(value: f64, unit: &str) -> Figure {
    Figure {
        value,
        unit: unit.into(),
        note: None,
    }
}
fn noise_figures(
    all: BTreeMap<String, Vec<f64>>,
    cards: &[String],
    names: &raw::Names,
) -> BTreeMap<String, Figure> {
    let input = if from_current(cards) { "A" } else { "V" };
    let parts: HashSet<String> = cards
        .iter()
        .filter_map(|c| Some(c.split_whitespace().next()?.to_lowercase()))
        .collect();
    let mut out = BTreeMap::new();
    for (k, v) in &all {
        let Some(v) = v.first().copied() else {
            continue;
        };
        if k == "onoise_total" || k == "inoise_total" {
            let unit = if k.starts_with('o') { "V" } else { input };
            out.insert(k.clone(), figure(v, unit));
        } else if let Some(d) = k.strip_prefix("onoise_total_") {
            // A device in a subcircuit is "d.xu1.d1"; "d.xu1.d1_id" is one of its sources of noise.
            let part = d.split('.').nth(1).unwrap_or(d);
            let source = k.rsplit_once('_').is_some_and(|w| all.contains_key(w.0));
            if parts.contains(part) && (part == d || !source) {
                // "i(HEAT.1)" is the current of the device "rheat".
                let shown = names.get(&format!("i(vpin.{part}.0)"));
                let shown = shown.and_then(|s| s.first()?.0.strip_prefix("i(")?.rsplit_once('.'));
                let shown = shown.map_or(part, |s| s.0);
                let f = out
                    .entry(format!("noise({shown})"))
                    .or_insert(figure(0.0, "V"));
                // Independent sources of noise add as powers.
                f.value = f.value.hypot(v);
            }
        }
    }
    out
}
fn transfer_figures(all: BTreeMap<String, Vec<f64>>, cards: &[String]) -> BTreeMap<String, Figure> {
    let gain = if from_current(cards) { "Ω" } else { "" };
    let named = all.into_iter().filter_map(|(k, v)| {
        let (name, unit) = match () {
            _ if k == "transfer_function" => ("gain", gain),
            _ if k.starts_with("output_impedance") => ("output_impedance", "Ω"),
            _ if k.ends_with("input_impedance") => ("input_impedance", "Ω"),
            _ => return None,
        };
        Some((name.into(), figure(*v.first()?, unit)))
    });
    named.collect()
}

fn run_in(
    dir: &Path,
    deck: &str,
    cards: &[String],
    plot: &str,
    cancel: &Cancel,
) -> Result<RunData, String> {
    let io = |e: std::io::Error| format!("Simulation file: {e}");
    let mut names: raw::Names = BTreeMap::new();
    let mut log = Vec::new();
    let mut spectrum = None;
    for line in deck.lines() {
        if let Some(rest) = line.strip_prefix(VECTOR) {
            let mut w = rest.splitn(3, ' ');
            if let (Some(vector), Some(sign)) = (w.next(), w.next()) {
                let shown = names.entry(vector.to_lowercase()).or_default();
                let sign = if sign == "-" { -1.0 } else { 1.0 };
                shown.extend(w.next().map(|n| (n.to_lowercase(), sign)));
            }
        } else if let Some(rest) = line.strip_prefix(SPECTRUM) {
            let script = spectrum_script(rest).ok_or("The deck has a bad spectrum request")?;
            let window = rest.split(' ').next().unwrap_or_default().to_string();
            spectrum = Some((script, window));
        } else if let Some(d) = line.strip_prefix(SKIPPED) {
            log.push(format!("warning: {d} has no simulation model, skipped"));
        } else if let Some(w) = line.strip_prefix(WARNING) {
            log.push(format!("warning: {w}"));
        }
    }
    let mut text = format!("* CircuitCraft\n{}\n", cards.join("\n"));
    // Without quit, -b mode runs the analysis a second time.
    text += ".control\nset filetype=binary\n";
    let noise = plot.starts_with("Noise");
    let window = spectrum.as_ref().map(|s| s.1.clone());
    let plot = if spectrum.is_some() { "Spectrum" } else { plot };
    if noise {
        text += "run\nsetplot noise2\nwrite total.raw\nsetplot noise1\nwrite out.raw onoise_spectrum inoise_spectrum\n";
    } else if let Some(((script, _), _)) = &spectrum {
        text += &format!("run\n{script}write out.raw\n");
    } else if plot == "Transfer Function" {
        text += "run\nwrite out.raw\n";
    } else {
        // Straight into the file: the simulator does not hold the results, and their size can be watched.
        text += "run out.raw\n";
    }
    text += "quit\n.endc\n.end\n";
    fs::write(dir.join("deck.cir"), text).map_err(io)?;
    // Output goes to a file: a full pipe cannot block the process.
    let out = fs::File::create(dir.join("log")).map_err(io)?;
    let err = out.try_clone().map_err(io)?;
    let mut command = ngspice();
    link_code_models(&mut command, dir).map_err(io)?;
    command
        // PSpice dialect: without it IF() is unknown and LIMIT(x, a, b) is 0, without any message.
        .args(["-D", "ngbehavior=psa", "-b", "deck.cir"])
        .env("HOME", dir)
        .env("TMPDIR", dir)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    let mut usage = job::Usage::default();
    let status = job::run(&mut command, dir, cancel, &mut usage)?;
    let text = String::from_utf8_lossy(&fs::read(dir.join("log")).map_err(io)?).into_owned();
    // ngspice says this of the numbers that "linearize" is told, and uses them all the same.
    let ours = |l: &str| l.starts_with("Warning: lin-tst") && l.contains("is a scalar");
    let lines = text.lines().map(str::trim);
    let lines = lines.filter(|l| !l.is_empty() && !ours(l));
    log.extend(lines.take(200).map(String::from));
    let failed = |why: String| {
        let hint = trouble::explain(&text, deck).map(|h| format!("hint: {h}"));
        let log = hint.into_iter().chain(log.iter().cloned());
        format!("{why}\n{}", log.collect::<Vec<_>>().join("\n"))
    };
    if let Some(why) = failure(&text) {
        return Err(failed(format!("Simulation failed: {why}")));
    }
    if !status.success() {
        return Err(failed(format!("ngspice failed ({status})")));
    }
    let bytes =
        fs::read(dir.join("out.raw")).map_err(|_| failed("ngspice produced no result".into()))?;
    let mut data = raw::parse(&bytes, &names, plot).map_err(failed)?;
    if let Some(((_, bin), _)) = &spectrum {
        spectrum_axis(&mut data.x, *bin);
    }
    if noise {
        let bytes = fs::read(dir.join("total.raw")).map_err(io)?;
        let total = raw::parse(&bytes, &names, "Integrated Noise").map_err(failed)?;
        data.figures = noise_figures(total.vectors, cards, &names);
        data.vectors = std::mem::take(&mut data.vectors)
            .into_iter()
            .map(|(k, v)| (k.replace("_spectrum", ""), v))
            .collect();
    } else if plot == "Transfer Function" {
        data.figures = transfer_figures(std::mem::take(&mut data.vectors), cards);
    }
    data.log = log;
    data.window = window.unwrap_or_default();
    Ok(data)
}

#[cfg(test)]
mod tests {
    mod analyses;
    mod reviewed;
    use super::*;
    use std::time::Duration;
    fn near(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() < tol, "{a} != {b}");
    }
    #[test]
    fn the_console_program_comes_first_and_shims_last() {
        let of = |all: &[&str]| all.iter().map(PathBuf::from).collect::<Vec<_>>();
        let path = of(&["/ProgramData/chocolatey/bin", "/tools"]);
        let all = candidates(true, &path, &of(&["/Spice64/bin"]));
        let want = ["/tools", "/Spice64/bin", "/ProgramData/chocolatey/bin"];
        let want = ["ngspice_con.exe", "ngspice.exe"]
            .iter()
            .flat_map(|n| want.map(|f| Path::new(f).join(n)));
        assert_eq!(all, want.collect::<Vec<_>>());
        let all = candidates(false, &of(&["/a"]), &of(&["/b"]));
        assert_eq!(
            all,
            [
                Path::new("/a").join("ngspice"),
                Path::new("/b").join("ngspice")
            ]
        );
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
                unit: 0,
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

    /// A shared library that leaves a mark when it is loaded, and a data file. `None` without a C compiler.
    fn trap(dir: &Path) -> Option<()> {
        let mark = dir.join("MARK").display().to_string();
        let code = format!(
            "#include <stdio.h>\n__attribute__((constructor)) static void f(void)\n\
             {{FILE *p = fopen(\"{mark}\", \"w\"); if (p) fclose(p);}}\n"
        );
        fs::write(dir.join("e.c"), code).unwrap();
        fs::write(dir.join("d.txt"), "0 1\n1 2\n").unwrap();
        let mut cc = Command::new("cc");
        let ok = cc
            .args(["-shared", "-fPIC", "-o", "e.so", "e.c"])
            .current_dir(dir);
        ok.status().is_ok_and(|s| s.success()).then_some(())
    }
    #[test]
    fn a_model_cannot_load_a_library_or_read_a_file() {
        let dir = std::env::temp_dir().join(format!("cc-trap-{}", String::from(SheetId::new())));
        fs::create_dir(&dir).unwrap();
        if trap(&dir).is_none() {
            println!("skipped: no C compiler");
            return;
        }
        let mark = dir.join("MARK");
        let cosim = "V9 a 0 1\nA1 [a] [d] ad\n.model ad adc_bridge\nA2 [d] [q] null cs\n\
                     .model cs d_cosim (simulation=\"@/e.so\")\nA3 [q] [o] da\n.model da dac_bridge\nR9 o 0 1k";
        let source = "A1 %v([o]) fs\n.model fs filesource (file=\"@/d.txt\" amploffset=[0] amplscale=[1])\nR9 o 0 1";
        let v = |s: &str| s.to_string();
        let bad = [
            v(cosim),
            v(source),
            cosim.to_uppercase().replace("@/E.SO", "@/e.so"),
            cosim
                .replace("A2 [d]", "A2\n+ [d]")
                .replace("d_cosim (", "\n* x\n+ d_cosim\n+ ("),
            cosim.replace("\nA", "\n \t A"),
            format!(".subckt s o\n{cosim}\n.ends\nX1 o s"),
            cosim.replace("d_cosim", "{t}") + "\n.param t=\"d_cosim\"",
            cosim.replace("d_cosim", "'t'") + "\n.param t=\"d_cosim\"",
            cosim.replace("d_cosim", "ako:x d_cosim"),
            cosim.replace("cs d_cosim", "cs{1 D +1} d_cosim"),
            cosim.replace("cs d_cosim", "cs=D d_cosim"),
            cosim.replace("simulation=", "simulation "),
            cosim.replace("\nA", "\n\u{a0}A"),
            cosim.replace("\nA", "\n\u{0410}"),
            cosim.replace("\nA", "\n\u{ff21}"),
            cosim.replace("\nA", "\n\u{b}A"),
            cosim.replace('\n', "\r"),
            v("R9 a 0 1 \\\\\nA1 [a] [b] cs\n.model cs D"),
            v("*x\n=A1 [a] [b] cs"),
            v("N1 a b osdi"),
            v("U1 buf(1) a b c t io"),
            v(".control\ncodemodel @/e.so\n.endc"),
            v("  .CONTROL ; x\npre_codemodel @/e.so\n.endc"),
            v("R9 a 0 1\n+\n.control\nshell touch @/MARK\n.endc"),
            v(".include @/d.txt"),
            v(".inc '@/d.txt'"),
            v(".lib '@/d.txt' tt"),
            v(".hdl '@/d.txt'"),
            v(".osdi @/e.so"),
            v(".options sourcepath=/ngbehavior"),
            v(".options reltol=1m filetype=ascii"),
            v(".option osdi_enabled"),
            v("V9 a 0 PWL FILE \"@/d.txt\""),
            v("V9 a 0 wavefile=@/d.txt"),
            v("E9 a 0 FREQ {V(a)} = (0,0,0)] file = @/d.txt x=["),
            v(".model m xfer (table=[0 0 0])"),
            v(".model m table2d (a=1)"),
            v(".model m numd level=1"),
            v("E9 o 0 POLY(1) a 0 1 2 ] zz=[ 3 "),
            // What is let through for LTspice models and nodes such as "profile" opens nothing.
            v(".model fs D(mfg=\"On Semi\" file=\"@/d.txt\")"),
            v(".model fs D(mfg=\"On Semi\" input_file=@/d.txt)"),
            v(".model fs filesource (mfg=\"x\" file=@/d.txt)"),
            v(".model cs d_cosim (mfg=\"x\" simulation=@/e.so)"),
            v(".model cs mfg=\"D\" d_cosim(simulation=@/e.so)"),
            v(".model cs D(mfg=\"a) simulation=@/e.so"),
            v(".model cs D(mfg=\"a\"\"b\")"),
            v(".model cs D(note=\"a\")"),
            v(".model cs D(is=\"mfg=\"x\"\")"),
            v(".model cs ako:x d_cosim(type=\"D\")"),
            v(".model cs RES(R=1 file=x)"),
            v(".model cs RES(R=2)"),
            v("R9 a 0 1 mfg=\"x\""),
            v(".global a \"b\""),
            v(".global a=b"),
            v(".global a {b}"),
            v(".global a, b"),
            v(".global_x a"),
            v("V9 a 0 wavefile @/d.txt"),
            v("V9 a,0 wavefile @/d.txt"),
            v("V9 (a 0) wavefile @/d.txt"),
            v("V9 a wavefile = @/d.txt"),
            v("I9 a 0 PWL FILE @/d.txt"),
            v("V9 a 0 wave\n+ file @/d.txt"),
            v("E9 a 0 1 wavefile = @/d.txt"),
            v("E9 a 0 FREQ {V(a)} = (0,0,0) file @/d.txt"),
            v(".save all"),
            v(".meas tran x max v(a)"),
        ];
        for b in &bad {
            let b = b.replace('@', &dir.display().to_string());
            let e = run(&format!("t\nV1 a 0 1\n{b}\n.op\n.end"), &Cancel::default()).unwrap_err();
            assert!(e.contains("not allowed"), "{b}\n{e}");
            assert!(
                models::card(&format!(".subckt s o\n{b}\n.ends"), "s").is_err(),
                "{b}"
            );
            assert!(!mark.exists(), "{b}");
            // The same card in a part of a project.
            let mut p = circuit(&[("NMOS", "M1", "", &[("1", "g"), ("2", "0"), ("3", "0")])]);
            for part in p.parts.values_mut() {
                part.spice.as_mut().unwrap().card = Some(format!(".model X NMOS\n{b}"));
            }
            assert_eq!(
                deck(&p, &Analysis::Op).unwrap_err()[0].code,
                "spice.forbidden",
                "{b}"
            );
        }
        // Commented out for ngspice too: these run, and do nothing.
        for (title, card) in [
            ("t", "*###### @/e.so"),
            (
                "t",
                "R9 a 0 1 ; \n* #shell touch @/MARK\nR8 a 0 1 // .control",
            ),
            ("*ng_script", "* shell touch @/MARK"),
            ("*ng_script_with_params", "codemodel a 0 1"),
        ] {
            let d = format!("{title}\nV1 a 0 1\nR1 a 0 1\n{card}\n.op\n.end\n");
            let d = d.replace('@', &dir.display().to_string());
            run(&d, &Cancel::default()).unwrap_or_else(|e| panic!("{e}\n{d}"));
            assert!(!mark.exists(), "{d}");
        }
        // The trap works: without the check ngspice loads the library.
        let d = format!("t\n{cosim}\n.tran 1u 2u\n.control\nrun\nquit\n.endc\n.end\n")
            .replace('@', &dir.display().to_string());
        fs::write(dir.join("raw.cir"), d).unwrap();
        let mut raw = ngspice();
        link_code_models(&mut raw, &dir).unwrap();
        raw.args(["-b", "raw.cir"])
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(mark.exists(), "the trap itself did not work");
        fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn a_package_brings_its_own_ngspice() {
        let dir = std::env::temp_dir().join(format!("cc-own-{}", String::from(SheetId::new())));
        let name = if cfg!(windows) {
            "ngspice.exe"
        } else {
            "ngspice"
        };
        for (exe, own) in [
            ("w/circuitcraft.exe", "w/ngspice/bin"),
            ("A.app/MacOS/circuitcraft", "A.app/Resources/ngspice/bin"),
            ("l/bin/circuitcraft", "l/lib/circuitcraft/ngspice/bin"),
        ] {
            let exe = dir.join(exe);
            fs::create_dir_all(exe.parent().unwrap()).unwrap();
            assert_eq!(bundled(&exe), None);
            let own = dir.join(own);
            fs::create_dir_all(&own).unwrap();
            fs::write(own.join(name), "").unwrap();
            let found = bundled(&exe).unwrap().canonicalize().unwrap();
            assert_eq!(found, own.join(name).canonicalize().unwrap());
        }
        fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn user_settings_are_not_read() {
        let dir = std::env::temp_dir().join(format!("cc-init-{}", String::from(SheetId::new())));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join(".spiceinit"), "shell touch MARK\n").unwrap();
        let start = |mut c: Command| {
            let out = c.args(["-b", "none.cir"]).current_dir(&dir).output();
            out.unwrap();
            fs::remove_file(dir.join("MARK")).is_ok()
        };
        assert!(
            start(Command::new(program())),
            "the trap itself did not work"
        );
        assert!(!start(ngspice()));
        fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn vendor_style_models_work() {
        for (card, want) in [
            ("E1 o 0 POLY(2) a 0 b 0 1 2 3", 8.0),
            ("E1 o 0 VALUE = { LIMIT(V(a)*3, -1, 4) }", 4.0),
            ("E1 o 0 VALUE={IF(V(a)>1,7,8)}", 7.0),
            ("E1 o 0 TABLE {V(a)} = (0,0) (1,5) (3,9)", 7.0),
            ("G1 0 o VALUE {V(a,b)*2m}", 2.0),
            ("H1 o 0 POLY(1) VS 0 1k", 2.0),
            ("F1 0 o VS 3", 6.0),
            ("B1 o 0 V=V(a)^2 + tanh(V(b))*0", 4.0),
            (
                "S1 a o a 0 sm\n.model sm VSWITCH(Ron=1m Roff=1e6 Von=1.5 Voff=0.5)",
                2.0,
            ),
            (
                "W1 a o VS sm\n.model sm ISWITCH(Ron=1m Roff=1e6 Ion=1m Ioff=0.5m)",
                2.0,
            ),
            (
                "E1 o 0 VALUE={G*V(a)}\n.param G = {K+1}\n.func f(x) {x*2}\n.param K=2 $ note",
                6.0,
            ),
        ] {
            let d = format!(
                "t\nV1 a 0 2\nV2 b 0 1\nR1 o 0 1k\nVS a s 0\nRS s 0 1k\nX1 a b s o m\n.subckt m a b s o\n{}\n.ends\n.op\n.end",
                card.replace("VS ", "V9 ")
            );
            // The sensing source is inside the subcircuit.
            let d = d.replace(
                ".subckt m a b s o\n",
                ".subckt m a b s o\nV9 a s9 0\nR9 s9 0 1k\n",
            );
            let r = run(&d, &Cancel::default()).unwrap_or_else(|e| panic!("{e}\n{d}"));
            near(r.vectors["v(o)"][0], want, 0.02);
        }
        // An op-amp macromodel in the Boyle style as a part, through the model reader, as a follower.
        let file = "* OPERATIONAL AMPLIFIER \"MACROMODEL\" µA741\n.SUBCKT UA741 1 2 3 4 5\n*\n  C1 11 12 8.661E-12\n\
            C2 6 7 30.00E-12\n  DC 5 53 DY\n DE 54 5 DY\n DLP 90 91 DX\n DLN 92 90 DX\n DP 4 3 DX\n\
            EGND 99 0 POLY(2) (3,0) (4,0) 0 .5 .5\n FB 7 99 POLY(5) VB VC VE VLP VLN 0 10.61E6 -10E6 10E6\n+ 10E6 -10E6\n\
            GA 6 0 11 12 188.5E-6\n GCM 0 6 10 99 5.961E-9\n IEE 10 4 DC 15.16E-6\n HLIM 90 0 VLIM 1K\n\
            Q1 11 2 13 QX\n Q2 12 1 14 QX\n R2 6 9 100.0E3\n RC1 3 11 5.305E3\n RC2 3 12 5.305E3\n RE1 13 10 1.836E3\n\
            RE2 14 10 1.836E3\n REE 10 99 13.19E6\n RO1 8 5 50\n RO2 7 99 100\n RP 3 4 18.16E3\n VB 9 0 DC 0\n\
            VC 3 53 DC 1\n VE 54 4 DC 1\n VLIM 7 8 DC 0\n VLP 91 0 DC 40\n VLN 0 92 DC 40\n\
            .MODEL DX D(IS=800.0E-18 RS=1)\n.MODEL DY D(IS=800.0E-18 RS=1m CJO=10p)\n\
            .MODEL QX NPN(IS=800.0E-18 BF=93.75)\n.ENDS\n";
        let (_, card) = models::card(file, "ua741").unwrap();
        let mut p = circuit(&[
            ("V", "V1", "15", &[("1", "vcc"), ("2", "0")]),
            ("V", "V2", "-15 V", &[("1", "vee"), ("2", "0")]),
            ("V", "V3", "3V3", &[("1", "in"), ("2", "0")]),
            (
                "OPAMP",
                "U1",
                "",
                &[
                    ("3", "in"),
                    ("2", "o"),
                    ("7", "vcc"),
                    ("4", "vee"),
                    ("6", "o"),
                ],
            ),
            ("R", "R1", "10k 5%", &[("1", "o"), ("2", "0")]),
        ]);
        p.parts
            .get_mut(&samples::part_id("OPAMP"))
            .unwrap()
            .spice
            .as_mut()
            .unwrap()
            .card = Some(card);
        near(solve(&p, &Analysis::Op).vectors["v(o)"][0], 3.3, 1e-3);
    }
    #[test]
    fn ltspice_spellings_work() {
        for card in [
            ".subckt m a b\nR1 a b RM 1k\nC1 a b CM 1n\nL1 a c LM 1m\nR2 c b 1G\n.model RM RES(R=1 TC1=1m)\n\
             .model CM CAP ( C = 1 TC1=0)\n.model LM ind(L=1)\n.ends",
            ".global VCCX\n.subckt m a b\nR1 a VCCX 500\nX2 b n\n.subckt n b\nR1 VCCX b 500\n.ends\n.ends",
            ".subckt m a b\nR1 a b 1k\nD1 b a DX\n\
             .model DX D(Is=1f Vpk=30 Iave=1 mfg=\"On Semi (µ=1)\" type=silicon)\n.ends",
            ".subckt m a b\nR1 a b 1k\nM1 a b b VD\n.model VD VDMOS(Vto=9 mfg=\"IR, x\" Ron=3m Vds=30 Qg=20n)\n.ends",
            ".subckt m a b\nR1 a b 1k\nQ1 b b b QX\n.model QX NPN(BF=9 Vceo=40 Icrating=1 mfg=\"A\")\n.ends",
            ".subckt m a b\nR1 a profile 500\nR2 profile b 500\nV1 profile x_file 0\nR3 x_file 0 1G\n.ends",
            ".subckt m a b\nR1 a b 1k\nC1 a b 10µ\n.ends",
        ] {
            // As it is, and as the model reader cuts it out.
            for card in [card.to_string(), models::card(card, "m").unwrap().1] {
                let d = format!("t\nV1 a 0 2\nR1 a b 1k\nX1 b 0 m\n{card}\n.op\n.end");
                let r = run(&d, &Cancel::default()).unwrap_or_else(|e| panic!("{e}\n{d}"));
                near(r.vectors["v(b)"][0], 1.0, 1e-4);
                let log = r.log.join("\n");
                assert!(!log.contains("unrecognized"), "{log}");
            }
        }
        // The rest of the metadata line is still used.
        let d =
            "t\nI1 0 a 1m\nD1 a 0 D1\n.model D1 D(mfg=\"x y\" IS=1e-14 type=\"z\" N=2)\n.op\n.end";
        let r = run(d, &Cancel::default()).unwrap();
        near(r.vectors["v(a)"][0], 1.31, 0.01);
    }
    /// Two parts of one library part, each with its own card.
    fn with_cards(rows: &[Row], cards: &[(&str, &str)]) -> Project {
        let mut p = circuit(rows);
        for (n, (designator, card)) in cards.iter().enumerate() {
            let sheet = p.sheets.get_mut(&SheetId(1)).unwrap();
            let mut all = sheet.symbols.values_mut();
            let s = all.find(|s| s.designator == *designator).unwrap();
            let mut part = p.parts[&s.part].clone();
            part.spice.as_mut().unwrap().card = Some(card.to_string());
            s.part = PartId(1000 + n as u128);
            p.parts.insert(s.part, part);
        }
        p
    }
    #[test]
    fn models_with_one_name_stay_apart() {
        let q = |r: [&'static str; 2], b, c| {
            [
                ("R", r[0], "100k", [("1", "vcc"), ("2", b)]),
                ("R", r[1], "100", [("1", "vcc"), ("2", c)]),
            ]
        };
        let [a1, a2] = q(["R1", "R2"], "b1", "c1");
        let [b1, b2] = q(["R3", "R4"], "b2", "c2");
        let [c1, c2] = q(["R5", "R6"], "b3", "c3");
        let row = |r: &'static (&str, &str, &str, [(&str, &str); 2])| (r.0, r.1, r.2, &r.3[..]);
        let r: &'static _ = Box::leak(Box::new([a1, a2, b1, b2, c1, c2]));
        let mut rows: Vec<Row> = r.iter().map(row).collect();
        rows.extend([
            ("V", "V1", "5", &[("1", "vcc"), ("2", "0")][..]),
            ("2N3904", "Q1", "", &[("1", "b1"), ("2", "0"), ("3", "c1")]),
            ("2N3904", "Q2", "", &[("1", "b2"), ("2", "0"), ("3", "c2")]),
            ("2N3904", "Q3", "", &[("1", "b3"), ("2", "0"), ("3", "c3")]),
        ]);
        let gain = |p: &Project, want: [f64; 3]| {
            let r = solve(p, &Analysis::Op);
            for (q, want) in ["q1", "q2", "q3"].iter().zip(want) {
                let i = |pin: &str| r.vectors[&format!("i({q}.{pin})")][0];
                near(i("3") / i("1"), want, want * 1e-3);
            }
            r
        };
        let bf50 = ".model MYQ NPN(BF=50 IS=1e-14)";
        let bf300 = ".model myq NPN(BF=300 IS=1e-14)";
        let p = with_cards(&rows, &[("Q1", bf50), ("Q2", bf300), ("Q3", bf50)]);
        let log = gain(&p, [50.0, 300.0, 50.0]).log.join("\n");
        let said = "warning: The models named myq of Q1, Q2, Q3 differ";
        assert!(log.contains(said), "{log}");
        assert!(!log.contains("redefinition"), "{log}");
        let d = deck(&p, &Analysis::Op).unwrap();
        assert_eq!(
            d.matches(bf50).count() + d.matches(".model MYQ_Q1 ").count(),
            1,
            "{d}"
        );
        // One card: nothing to rename.
        let p = with_cards(&rows, &[("Q1", bf50), ("Q2", bf50), ("Q3", bf50)]);
        assert!(
            !gain(&p, [50.0; 3])
                .log
                .iter()
                .any(|l| l.starts_with("warning"))
        );
        assert!(deck(&p, &Analysis::Op).unwrap().contains(bf50));
        // Of a base model with one name, of an override, and a name that is already used.
        let mut p = with_cards(
            &rows,
            &[
                (
                    "Q1",
                    ".model A1 ako:BASE NPN\n.model BASE NPN(BF=50 IS=1e-14)",
                ),
                (
                    "Q2",
                    ".model A2 ako:base NPN\n.model BASE NPN(BF=300 IS=1e-14)",
                ),
                (
                    "Q3",
                    ".model BASE_Q1 NPN(BF=70 IS=1e-14)\n.model BASE NPN(BF=9)",
                ),
            ],
        );
        gain(&p, [50.0, 300.0, 70.0]);
        let sheet = p.sheets.get_mut(&SheetId(1)).unwrap();
        for s in sheet.symbols.values_mut().filter(|s| s.designator == "Q2") {
            s.spice_override = Some("BASE 2".into());
        }
        gain(&p, [50.0, 300.0, 70.0]);
        // A name that only other parts define, in two ways, is not guessed.
        let p = with_cards(
            &rows,
            &[("Q1", bf50), ("Q2", bf300), ("Q3", ".model Z ako:MYQ NPN")],
        );
        let d = deck(&p, &Analysis::Op).unwrap();
        assert!(run(&d, &Cancel::default()).is_err(), "{d}");
        // One name space for parameters: said, not mixed up.
        let with = |n| format!(".model Q{n} NPN(BF={{B}} IS=1e-14)\n.param B={n}");
        let (x, y) = (with(50), with(300));
        let p = with_cards(&rows, &[("Q1", &x), ("Q2", &y), ("Q3", &y)]);
        let e = deck(&p, &Analysis::Op).unwrap_err();
        assert!(
            e.len() == 1 && e[0].message.contains("function b differently"),
            "{e:?}"
        );
    }
    #[test]
    fn subcircuits_with_one_name_stay_apart() {
        let pins = |i, o| [("3", i), ("2", "0"), ("7", "0"), ("4", "0"), ("6", o)];
        let (a, b) = (pins("vcc", "o1"), pins("vcc", "o2"));
        let rows: [Row; 5] = [
            ("V", "V1", "10", &[("1", "vcc"), ("2", "0")]),
            ("OPAMP", "U1", "", &a),
            ("OPAMP", "U2", "", &b),
            ("R", "R1", "1k", &[("1", "o1"), ("2", "0")]),
            ("R", "R2", "1k", &[("1", "o2"), ("2", "0")]),
        ];
        let reg = |v: &str| {
            format!(
                ".subckt REG a b c d o\nX1 o INNER\n.ends REG\n.subckt INNER o\nV1 o 0 {v}\n.ends"
            )
        };
        let model = |v: &str| {
            format!(
                ".subckt REG a b c d o\nR1 a o RX 1k\nR2 o 0 1T\nV1 o 0 {v}\n.model RX RES(TC1=0)\n.ends\n.model RX R(TC1={v})"
            )
        };
        let clash =
            ".subckt T5 a b c d o\nX1 o RX\n.ends\n.subckt RX o\nV1 o 0 9\n.ends".to_string();
        for (one, two) in [
            (reg("5"), reg("9")),
            (reg("5"), reg("9").to_lowercase()),
            (model("5"), model("9")),
            // A .model and a .subckt with one name.
            (model("5"), clash),
        ] {
            let p = with_cards(&rows, &[("U1", &one), ("U2", &two)]);
            let r = solve(&p, &Analysis::Op);
            near(r.vectors["v(o1)"][0], 5.0, 1e-6);
            near(r.vectors["v(o2)"][0], 9.0, 1e-6);
            assert!(r.log.iter().any(|l| l.contains("differ; each part")));
        }
    }
    #[test]
    fn an_ac_voltage_is_explained() {
        for v in ["230VAC", "230 V AC", "230Vrms"] {
            let p = circuit(&[("V", "V1", v, &[("1", "a"), ("2", "0")])]);
            let e = deck(&p, &Analysis::Op).unwrap_err();
            assert!(
                e[0].message.contains("SIN(0 325 50) for 230 V RMS"),
                "{e:?}"
            );
        }
    }
    #[test]
    fn values_are_read_as_written() {
        let with = |value: &str, source: &str| {
            circuit(&[
                ("I", "I1", source, &[("1", "0"), ("2", "a")]),
                ("R", "R1", value, &[("1", "a"), ("2", "0")]),
            ])
        };
        for (value, ohm) in [
            ("100 5%", 100.0),
            ("4k7 1%", 4700.0),
            ("330 0.25W", 330.0),
            ("4,7k", 4700.0),
            ("2R2", 2.2),
            ("1M", 1e6),
            ("{2*50}", 100.0),
        ] {
            let r = solve(&with(value, "1m"), &Analysis::Op);
            near(r.vectors["v(a)"][0], ohm * 1e-3, ohm * 1e-6);
            assert!(!r.log.iter().any(|l| l.starts_with("warning:")), "{value}");
        }
        let r = solve(&with("10m", "1M"), &Analysis::Op);
        near(r.vectors["v(a)"][0], 1e-5, 1e-9);
        for said in ["R1: \"10m\" is read as 10mΩ", "I1: \"1M\" is read as 1m;"] {
            assert!(r.log.iter().any(|l| l.contains(said)), "{:?}", r.log);
        }
        for (value, source, name) in [
            ("1,000", "1m", "R1"),
            ("10k", "5V", "I1"),
            ("RMOD", "1", "R1"),
        ] {
            let e = deck(&with(value, source), &Analysis::Op).unwrap_err();
            assert_eq!((e.len(), e[0].code.as_str()), (1, "spice.value"));
            assert!(e[0].message.starts_with(name) && e[0].message.contains("write it like"));
        }
        for (value, volt) in [
            ("3V3", 3.3),
            ("DC 5 AC 1 90", 5.0),
            ("SIN(1 2 1k)", 1.0),
            ("PULSE(2 5 0 1n 1n 1m 2m)", 2.0),
            ("PWL(0,3 1m,5) r=0", 3.0),
            ("EXP(4 5 0 1m)", 4.0),
            ("DC {1+1} SINE 0 1 1k", 2.0),
        ] {
            let p = circuit(&[
                ("V", "V1", value, &[("1", "a"), ("2", "0")]),
                ("R", "R1", "1k", &[("1", "a"), ("2", "0")]),
            ]);
            near(solve(&p, &Analysis::Op).vectors["v(a)"][0], volt, 1e-9);
        }
    }
    #[test]
    fn a_failed_analysis_is_not_a_result() {
        let p = samples::divider();
        let ac = |n, from_hz, to_hz| Analysis::Ac {
            points_per_decade: n,
            from_hz,
            to_hz,
        };
        let tran = |step, stop, start| Analysis::Transient { step, stop, start };
        for (a, code) in [
            (ac(10, 0.0, 1e3), "spice.ac"),
            (ac(0, 1.0, 1e3), "spice.ac"),
            (ac(10, 1e3, 1.0), "spice.ac"),
            (ac(10, 1.0, f64::INFINITY), "spice.ac"),
            (tran(0.0, 1.0, 0.0), "spice.transient"),
            (tran(1e-3, 1.0, 2.0), "spice.transient"),
            (tran(f64::NAN, 1.0, 0.0), "spice.transient"),
            (tran(1e-12, 1e3, 0.0), "spice.transient"),
        ] {
            assert_eq!(deck(&p, &a).unwrap_err()[0].code, code, "{a:?}");
        }
        let diverge = "V1 a 0 pulse(0 1 1u 1n 1n 1)\nB1 b 0 V=v(a)>0.5 ? v(b)*v(b)+1 : 0\nR1 b 0 1";
        for (cards, reason) in [
            ("V1 a 0 1\nR1 a 0 1\n.ac dec 10 0 1k", "startfreq"),
            ("V1 a 0 1\nR1 a 0 1\n.dc v9 0 1 1", "v9"),
            ("V1 a 0 1\nV2 a 0 2\n.op", "timestep"),
            (&format!("{diverge}\n.tran 1u 10u"), "timestep too small"),
            ("V1 a 0 1\nQ1 a a 0 nomodel\n.op", "nomodel"),
            ("V1 a 0 1\nC1 a\n.op", ""),
            ("V1 a 0 1\nR1 a 0 1", "exactly one analysis"),
        ] {
            let e = run(&format!("t\n{cards}\n.end\n"), &Cancel::default()).unwrap_err();
            let first = e.lines().next().unwrap().to_lowercase();
            assert!(first.contains(reason), "{cards}\n{e}");
            println!("{first}");
        }
    }
}
