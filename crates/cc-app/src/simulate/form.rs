//! What to simulate: the analysis, how often, and the settings of the solver.
use super::{Kind, Sim};
use cc_model::{Analysis, Project};
use cc_spice::{WINDOWS, expr::number};
use cc_ui::{dock, forms, shell::Tone};
use egui::Ui;
use serde_json::{Value, json};

pub const KINDS: [(&str, &str); 7] = [
    ("sim.op", "Operating point"),
    ("sim.transient", "Transient"),
    ("sim.ac", "AC sweep"),
    ("sim.dc", "DC sweep"),
    ("sim.noise", "Noise"),
    ("sim.transfer", "Transfer function"),
    ("sim.fft", "Spectrum (FFT)"),
];
const SHOWN_WINDOWS: [&str; 5] = [
    "None (whole periods)",
    "Hanning",
    "Hamming",
    "Blackman",
    "Flat top",
];
const TEMPERATURE: &str = "Temperature";

/// The settings being typed; numbers may be written like "10u" or "1meg".
pub struct Form {
    pub kind: usize,
    pub tran: [String; 3],
    pub ac: [String; 3],
    pub dc: [String; 4],
    pub noise: [String; 3],
    pub fft: [String; 3],
    pub window: usize,
    pub output: String,
    /// Once, a sweep or Monte Carlo.
    pub repeat: usize,
    pub vary: String,
    pub sweep: [String; 3],
    pub log: bool,
    pub random: [String; 2],
    pub uniform: usize,
    /// Temperature, reltol and gmin; empty is the choice of ngspice.
    pub solver: [String; 3],
    pub gear: usize,
}
impl Default for Form {
    fn default() -> Self {
        Form {
            kind: 1,
            tran: ["10u", "10m", "0"].map(Into::into),
            ac: ["20", "1", "1meg"].map(Into::into),
            dc: ["V1", "0", "5", "0.1"].map(Into::into),
            noise: ["20", "1", "1meg"].map(Into::into),
            fft: ["1u", "10m", "0"].map(Into::into),
            window: 1,
            output: String::new(),
            repeat: 0,
            vary: String::new(),
            sweep: ["1k", "10k", "10"].map(Into::into),
            log: false,
            random: ["100", "1"].map(Into::into),
            uniform: 0,
            solver: Default::default(),
            gear: 0,
        }
    }
}
fn numbered(label: &str, s: &str) -> Result<f64, String> {
    number(s).ok_or(format!(
        "{label}: \"{s}\" is not a number. Use a form like 10u or 1meg."
    ))
}
fn positive(label: &str, s: &str) -> Result<f64, String> {
    match numbered(label, s)? {
        v if v > 0.0 => Ok(v),
        _ => Err(format!("{label} must be greater than zero")),
    }
}
fn times([step, stop, start]: &[String; 3]) -> Result<[f64; 3], String> {
    let (step, stop) = (positive("Step", step)?, positive("Stop", stop)?);
    let start = numbered("Start", start)?;
    if start < 0.0 || start >= stop {
        return Err("Start must be at least 0 and less than Stop".into());
    }
    Ok([step, stop, start])
}
fn band([points, from, to]: &[String; 3]) -> Result<(u32, f64, f64), String> {
    let points = positive("Points per decade", points)?;
    let (from, to) = (positive("From", from)?, positive("To", to)?);
    if to <= from || points < 1.0 {
        return Err("To must be greater than From, and Points per decade at least 1".into());
    }
    Ok((points as u32, from, to))
}
impl Form {
    pub fn analysis(&self) -> Result<Analysis, String> {
        let source = || match self.dc[0].trim() {
            "" => Err("Choose a source".to_string()),
            s => Ok(s.to_string()),
        };
        let output = || match self.output.trim() {
            "" => Err("Choose the output net".to_string()),
            s => Ok(s.to_string()),
        };
        Ok(match self.kind {
            0 => Analysis::Op,
            1 => {
                let [step, stop, start] = times(&self.tran)?;
                Analysis::Transient { step, stop, start }
            }
            2 => {
                let (points_per_decade, from_hz, to_hz) = band(&self.ac)?;
                Analysis::Ac {
                    points_per_decade,
                    from_hz,
                    to_hz,
                }
            }
            3 => {
                let step = numbered("Step", &self.dc[3])?;
                if step == 0.0 {
                    return Err("Enter a Step other than zero".into());
                }
                Analysis::DcSweep {
                    source: source()?,
                    from: numbered("From", &self.dc[1])?,
                    to: numbered("To", &self.dc[2])?,
                    step,
                }
            }
            4 => {
                let (points_per_decade, from_hz, to_hz) = band(&self.noise)?;
                Analysis::Noise {
                    output: output()?,
                    source: source()?,
                    points_per_decade,
                    from_hz,
                    to_hz,
                }
            }
            5 => Analysis::TransferFunction {
                output: output()?,
                source: source()?,
            },
            _ => {
                let [step, stop, start] = times(&self.fft)?;
                Analysis::Fft {
                    step,
                    stop,
                    start,
                    window: WINDOWS[self.window.min(WINDOWS.len() - 1)].into(),
                }
            }
        })
    }
    /// The command and its parameters. `signals`: the curves a family of runs keeps.
    pub fn request(&self, signals: &[String]) -> Result<(&'static str, Value), String> {
        let mut options = json!({});
        for (key, label, text) in [
            ("temperature", "Temperature", &self.solver[0]),
            ("reltol", "Tolerance", &self.solver[1]),
            ("gmin", "Least conductance", &self.solver[2]),
        ] {
            if !text.trim().is_empty() {
                options[key] = json!(numbered(label, text)?);
            }
        }
        if self.gear > 0 {
            options["method"] = json!("gear");
        }
        let mut ask = json!({"analysis": self.analysis()?, "options": options});
        if self.repeat == 0 {
            return Ok(("sim.run", ask));
        }
        ask["signals"] = json!(signals);
        if self.repeat == 1 {
            if self.vary.is_empty() {
                return Err("Choose what to sweep".into());
            }
            ask["vary"] = json!(self.vary);
            ask["from"] = json!(numbered("From", &self.sweep[0])?);
            ask["to"] = json!(numbered("To", &self.sweep[1])?);
            ask["points"] = json!(positive("Points", &self.sweep[2])? as u64);
            ask["log"] = json!(self.log);
            return Ok(("sim.sweep", ask));
        }
        ask["runs"] = json!(positive("Runs", &self.random[0])? as u64);
        ask["seed"] = json!(numbered("Seed", &self.random[1])?.max(0.0) as u64);
        ask["distribution"] = json!(["gaussian", "uniform"][self.uniform.min(1)]);
        Ok(("sim.monte_carlo", ask))
    }
}

/// The parts whose element is one of these, by designator.
pub fn parts(p: &Project, elements: &str) -> Vec<String> {
    let all = p.sheets.values().flat_map(|s| s.symbols.values());
    let fits = |y: &&cc_model::Symbol| {
        let model = p.parts.get(&y.part).and_then(|q| q.spice.as_ref());
        model.is_some_and(|m| m.nodes != ["0"] && elements.contains(m.element.to_ascii_uppercase()))
    };
    let mut out: Vec<String> = all.filter(fits).map(|y| y.designator.clone()).collect();
    out.sort_unstable();
    out.dedup();
    out
}
/// A dropdown that keeps the text of the choice; what is gone is replaced by the first one.
pub fn pick(ui: &mut Ui, label: &str, options: &[String], now: &mut String) -> bool {
    let names: Vec<&str> = options.iter().map(String::as_str).collect();
    let at = names.iter().position(|n| n.eq_ignore_ascii_case(now));
    let mut i = at.unwrap_or_default();
    let changed = forms::choice_row(ui, label, &names, &mut i);
    if let Some(n) = names.get(i) {
        *now = (*n).into();
    }
    changed
}
/// A list this long is typed instead of scrolled.
const LIST: usize = 30;
fn net(ui: &mut Ui, nets: &[String], now: &mut String) {
    if nets.len() > LIST {
        forms::figure_row(ui, "Output net", now);
    } else if nets.is_empty() {
        dock::note(ui, Tone::Warning, "The schematic has no net to measure.");
    } else {
        pick(ui, "Output net", nets, now);
    }
}

pub fn show(ui: &mut Ui, sim: &mut Sim, p: &Project) {
    let nets = &sim.nets.1;
    let f = &mut sim.form;
    dock::rows(ui, |ui| {
        forms::choice_row(ui, "Analysis", &KINDS.map(|k| k.1), &mut f.kind);
        if matches!(f.kind, 4 | 5) {
            net(ui, nets, &mut f.output);
        }
        if matches!(f.kind, 3..=5) {
            let sources = parts(p, "VI");
            if sources.is_empty() {
                dock::note(ui, Tone::Warning, "The schematic has no source.");
            } else {
                pick(ui, "Source", &sources, &mut f.dc[0]);
            }
        }
        let time = &["Step (s)", "Stop (s)", "Start (s)"][..];
        let frequency = &["Points/decade", "From (Hz)", "To (Hz)"][..];
        let (labels, values): (&[&str], &mut [String]) = match f.kind {
            1 => (time, &mut f.tran),
            2 => (frequency, &mut f.ac),
            3 => (&["From", "To", "Step"], &mut f.dc[1..]),
            4 => (frequency, &mut f.noise),
            6 => (time, &mut f.fft),
            _ => (&[], &mut []),
        };
        for (label, value) in labels.iter().zip(values) {
            forms::figure_row(ui, label, value);
        }
        if f.kind == 6 {
            forms::choice_row(ui, "Window", &SHOWN_WINDOWS, &mut f.window);
        }
        if let Err(e) = f.analysis() {
            dock::note(ui, Tone::Error, &e);
        }
    });
    dock::section(ui, "Repeat", |ui| {
        let ways = ["Once", "Sweep", "Monte Carlo"];
        forms::choice_row(ui, "Runs", &ways, &mut f.repeat);
        if f.repeat == 1 {
            let mut all = parts(p, "RCLVI");
            all.push(TEMPERATURE.into());
            pick(ui, "Vary", &all, &mut f.vary);
            for (label, value) in ["From", "To", "Points"].iter().zip(&mut f.sweep) {
                forms::figure_row(ui, label, value);
            }
            forms::check_row(ui, "Equal factors between points", &mut f.log);
        } else if f.repeat == 2 {
            forms::figure_row(ui, "Number of runs", &mut f.random[0]);
            forms::figure_row(ui, "Seed", &mut f.random[1]);
            let spreads = ["Normal, 3 sigma", "Uniform"];
            forms::choice_row(ui, "Distribution", &spreads, &mut f.uniform);
            let text = "Parts vary by their field \"tolerance\"; without it resistors by 1 %, capacitors by 10 % and inductors by 20 %.";
            dock::note(ui, Tone::Plain, text);
        }
        if f.repeat > 0
            && let Err(e) = f.request(&[])
            && f.analysis().is_ok()
        {
            dock::note(ui, Tone::Error, &e);
        }
    });
    // Closed until someone needs it.
    let id = ui.scope_id().with(("section", "Advanced"));
    ui.data_mut(|d| {
        d.get_temp_mut_or(id, false);
    });
    dock::section(ui, "Advanced", |ui| {
        let labels = ["Temperature (°C)", "Tolerance", "Min. conductance"];
        for (label, value) in labels.iter().zip(&mut f.solver) {
            forms::figure_row(ui, label, value);
        }
        forms::choice_row(ui, "Method", &["Trapezoidal", "Gear"], &mut f.gear);
        let text = "Empty fields use 27 °C, reltol 0.001 and gmin 1e-12. Without a solution try reltol 0.01, gmin 1e-10 and Gear.";
        dock::note(ui, Tone::Plain, text);
    });
}
/// Is the result one that has frequencies on a logarithmic axis?
pub fn log_x(sim: &Sim, kind: Kind) -> bool {
    match kind {
        Kind::Ac | Kind::Noise | Kind::Spectrum => true,
        Kind::Sweep => sim.family.as_ref().is_some_and(|f| f.log),
        _ => false,
    }
}
