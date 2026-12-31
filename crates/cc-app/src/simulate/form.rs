//! What to simulate: the analysis, how often, and the settings of the solver.
use super::{Kind, Sim};
use cc_model::{Analysis, Project};
use cc_spice::WINDOWS;
use cc_spice::study::{compares_models, present};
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

pub const REPEAT: [&str; 5] = [
    "Once",
    "Sweep",
    "Monte Carlo",
    "Find a value",
    "Impedance of a net",
];
/// Something that changes from run to run.
#[derive(Clone)]
pub struct Vary {
    pub what: String,
    /// Of the model of a part; empty to compare models.
    pub parameter: String,
    /// From, to and points.
    pub range: [String; 3],
    pub log: bool,
    /// Names of parts whose models are compared.
    pub models: String,
    /// What the range was made for, and the range as it was made: another one was typed.
    made: (String, [String; 2], bool),
}
impl Default for Vary {
    fn default() -> Self {
        Vary {
            what: String::new(),
            parameter: String::new(),
            range: ["", "", "10"].map(Into::into),
            log: false,
            models: String::new(),
            made: Default::default(),
        }
    }
}
impl Vary {
    fn name(&self, p: &Project) -> String {
        let parameter = self.parameter.trim();
        if parameter.is_empty() || !modelled(p).contains(&self.what) {
            return self.what.clone();
        }
        format!("{}.{parameter}", self.what)
    }
    /// A range around the present value, unless the user typed one.
    fn propose(&mut self, p: &Project) {
        let name = self.name(p);
        let now = ([self.range[0].clone(), self.range[1].clone()], self.log);
        if name == self.made.0 {
            return;
        }
        if now == (self.made.1.clone(), self.made.2) {
            let round = |v: f64| text(format!("{v:.5e}").parse().unwrap_or(v));
            let source = parts(p, "VI").contains(&self.what);
            let (from, to, log) = match present(p, &name) {
                _ if name == TEMPERATURE => (-40.0, 85.0, false),
                Some(v) if source && v != 0.0 => (0.0, 2.0 * v, false),
                _ if source => (0.0, 5.0, false),
                Some(v) if v > 0.0 => (v / 10.0, v * 10.0, true),
                _ => {
                    // Nothing is known that it could be.
                    (self.range[0], self.range[1]) = Default::default();
                    self.log = false;
                    self.made = (name, Default::default(), false);
                    return;
                }
            };
            (self.range[0], self.range[1], self.log) = (round(from), round(to), log);
            self.made.1 = [self.range[0].clone(), self.range[1].clone()];
            self.made.2 = log;
        }
        self.made.0 = name;
    }
    /// The parameters of `sim.sweep` for it.
    fn ask(&self, p: &Project) -> Result<Value, String> {
        let name = self.name(p);
        if name.is_empty() {
            return Err("Choose what to vary".into());
        }
        if compares_models(p, &name) {
            let all = self.models.split(',').map(str::trim);
            let all: Vec<&str> = all.filter(|m| !m.is_empty()).collect();
            if all.is_empty() {
                return Err(format!(
                    "Name a parameter of the model of {name}, or parts whose models are compared"
                ));
            }
            return Ok(json!({"vary": name, "values": all}));
        }
        Ok(json!({
            "vary": name,
            "from": numbered("From", &self.range[0])?,
            "to": numbered("To", &self.range[1])?,
            "points": positive("Points", &self.range[2])? as u64,
            "log": self.log,
        }))
    }
    fn show(&mut self, ui: &mut Ui, p: &Project, points: bool) {
        let mut all = parts(p, "RCLVI");
        let models = modelled(p);
        all.extend(
            models
                .iter()
                .filter(|m| !all.contains(m))
                .cloned()
                .collect::<Vec<_>>(),
        );
        all.push(TEMPERATURE.into());
        if pick(ui, "Vary", &all, &mut self.what) {
            self.parameter.clear();
        }
        let model = models.contains(&self.what);
        if model {
            forms::figure_row(ui, "Parameter", &mut self.parameter);
        }
        self.propose(p);
        if model && self.parameter.trim().is_empty() {
            if !points {
                dock::note(
                    ui,
                    Tone::Plain,
                    "Name a parameter of its model, such as BF or IS.",
                );
                return;
            }
            forms::figure_row(ui, "or models of", &mut self.models);
            let text = "A parameter such as BF or IS is swept. Or name parts, separated by commas, to compare their \
                        models in this place.";
            dock::note(ui, Tone::Plain, text);
            return;
        }
        let rows = if points { 3 } else { 2 };
        for (label, value) in ["From", "To", "Points"]
            .iter()
            .zip(&mut self.range)
            .take(rows)
        {
            forms::figure_row(ui, label, value);
        }
        forms::check_row(ui, "Equal factors between points", &mut self.log);
    }
}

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
    /// One of `REPEAT`.
    pub repeat: usize,
    /// What a sweep and a search vary, and the second thing of a sweep.
    pub vary: [Vary; 2],
    pub two: bool,
    /// The saved measurement of a search, and its number.
    pub measure: String,
    pub goal: String,
    pub random: [String; 2],
    pub uniform: usize,
    /// Temperature, reltol and gmin; empty is the choice of ngspice.
    pub solver: [String; 3],
    pub gear: usize,
    /// The analysis of the project that the form shows, and why it cannot.
    pub(super) stored: Option<Option<Analysis>>,
    pub problem: Option<String>,
    /// The fields of the analysis when they were read or stored last.
    pub(super) seen: Fields,
}
/// What the analysis is made of.
pub(super) type Fields = (usize, Vec<String>);
impl Default for Form {
    fn default() -> Self {
        Form {
            kind: 1,
            tran: ["10u", "10m", "0"].map(Into::into),
            ac: ["20", "1", "1meg"].map(Into::into),
            dc: ["", "0", "5", "0.1"].map(Into::into),
            noise: ["20", "1", "1meg"].map(Into::into),
            fft: ["1u", "10m", "0"].map(Into::into),
            window: 1,
            output: String::new(),
            repeat: 0,
            vary: Default::default(),
            two: false,
            measure: String::new(),
            goal: String::new(),
            random: ["100", "1"].map(Into::into),
            uniform: 0,
            solver: Default::default(),
            gear: 0,
            stored: None,
            problem: None,
            seen: Fields::default(),
        }
    }
}
/// As `cc_spice` reads it, without the rounding of the multiplication: 10u is exactly 1e-5.
pub fn number(s: &str) -> Option<f64> {
    let plain = s.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    let with_unit = || format!("{:.14e}", cc_spice::expr::number(s)?).parse().ok();
    plain.or_else(with_unit)
}
/// The shortest text that is read back as exactly this number.
pub fn text(v: f64) -> String {
    let units = [
        ("", 1.0),
        ("m", 1e3),
        ("u", 1e6),
        ("n", 1e9),
        ("p", 1e12),
        ("k", 1e-3),
        ("meg", 1e-6),
    ];
    // 1e-5 * 1e6 is not quite 10.
    let near = |x: f64| format!("{x:.11e}").parse::<f64>().unwrap_or(x);
    let all = units
        .iter()
        .flat_map(|(u, k)| [v * k, near(v * k)].map(|x| format!("{x}{u}")));
    let all = all.chain([format!("{v:e}")]);
    let same = all.filter(|t| number(t) == Some(v));
    same.min_by_key(|t| {
        // An exponent is the last resort: 1meg before 1e6.
        let power = t.contains('e') && !t.ends_with("meg");
        (t.len() + usize::from(power), t.starts_with("0."))
    })
    .unwrap_or_default()
}
/// The name as the list has it.
fn known(name: &str, all: &[String]) -> String {
    let n = name.trim();
    let n = n
        .get(..2)
        .filter(|v| v.eq_ignore_ascii_case("v("))
        .and_then(|_| n[2..].strip_suffix(')'))
        .unwrap_or(n);
    let found = all.iter().find(|a| a.eq_ignore_ascii_case(n));
    found.cloned().unwrap_or_else(|| n.into())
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
    fn fields(&self) -> Fields {
        let all = [&self.tran[..], &self.ac, &self.dc, &self.noise, &self.fft].concat();
        let more = [self.output.clone(), self.window.to_string()];
        (self.kind, all.into_iter().chain(more).collect())
    }
    /// Shows the analysis of the project when it is another one than last time.
    pub fn follow(&mut self, p: &Project, nets: &[String]) {
        let now = p.analyses.values().next();
        if self.stored.as_ref().is_some_and(|s| s.as_ref() == now) {
            return;
        }
        let usual = Form::default();
        (self.kind, self.window, self.output) = (usual.kind, usual.window, usual.output);
        (self.tran, self.ac, self.dc) = (usual.tran, usual.ac, usual.dc);
        (self.noise, self.fft) = (usual.noise, usual.fft);
        let mut windows = true;
        let sources = parts(p, "VI");
        match now {
            None => {}
            Some(Analysis::Op) => self.kind = 0,
            Some(Analysis::Transient { step, stop, start }) => {
                (self.kind, self.tran) = (1, [*step, *stop, *start].map(text));
            }
            Some(Analysis::Ac {
                points_per_decade: n,
                from_hz,
                to_hz,
            }) => (self.kind, self.ac) = (2, [f64::from(*n), *from_hz, *to_hz].map(text)),
            Some(Analysis::DcSweep {
                source,
                from,
                to,
                step,
            }) => {
                let [from, to, step] = [*from, *to, *step].map(text);
                (self.kind, self.dc) = (3, [known(source, &sources), from, to, step]);
            }
            Some(Analysis::Noise {
                output,
                source,
                points_per_decade: n,
                from_hz,
                to_hz,
            }) => {
                (self.kind, self.noise) = (4, [f64::from(*n), *from_hz, *to_hz].map(text));
                (self.output, self.dc[0]) = (known(output, nets), known(source, &sources));
            }
            Some(Analysis::TransferFunction { output, source }) => {
                self.kind = 5;
                (self.output, self.dc[0]) = (known(output, nets), known(source, &sources));
            }
            Some(Analysis::Fft {
                step,
                stop,
                start,
                window,
            }) => {
                (self.kind, self.fft) = (6, [*step, *stop, *start].map(text));
                let at = WINDOWS.iter().position(|w| w == window);
                windows = at.is_some();
                self.window = at.unwrap_or(self.window);
            }
        }
        let why = match self.analysis() {
            Err(e) if now.is_some() => Some(e),
            _ if !windows => Some("its window is not one of the list".into()),
            _ => None,
        };
        self.problem = why.map(|e| {
            format!(
                "The analysis stored in the project cannot be used: {}. Change the settings to replace it.",
                e.trim_end_matches('.')
            )
        });
        self.stored = Some(now.cloned());
        self.seen = self.fields();
    }
    /// Before a run: the first source and net where none was chosen.
    pub fn fill(&mut self, p: &Project, nets: &[String]) {
        if self.problem.is_none() && (3..=5).contains(&self.kind) && self.dc[0].is_empty() {
            self.dc[0] = parts(p, "VI").into_iter().next().unwrap_or_default();
        }
        if self.problem.is_none() && (4..=5).contains(&self.kind) && self.output.is_empty() {
            self.output = nets.first().cloned().unwrap_or_default();
        }
    }
    /// The analysis that the user made of the stored one; it is told once.
    pub fn changed(&mut self) -> Option<Analysis> {
        let now = self.fields();
        if now == self.seen {
            return None;
        }
        let a = self.analysis().ok()?;
        (self.seen, self.problem) = (now, None);
        self.stored = Some(Some(a.clone()));
        Some(a)
    }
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
    pub fn request(
        &self,
        p: &Project,
        signals: &[String],
    ) -> Result<(&'static str, Value), String> {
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
        if self.repeat == 4 {
            if self.kind != 2 {
                return Err(
                    "Choose AC sweep as the analysis: the impedance is measured at its frequencies"
                        .into(),
                );
            }
            let (points, from, to) = band(&self.ac)?;
            let net = match self.output.trim() {
                "" => return Err("Choose the net".into()),
                n => n,
            };
            let ask = json!({"net": net, "from_hz": from, "to_hz": to, "points_per_decade": points, "options": options});
            return Ok(("sim.impedance", ask));
        }
        if self.repeat == 3 {
            let vary = self.vary[0].ask(p)?;
            if vary["values"].is_array() {
                return Err("Name a parameter of the model to look for".into());
            }
            for k in ["vary", "from", "to", "log"] {
                ask[k] = vary[k].clone();
            }
            if self.measure.is_empty() {
                return Err(
                    "Save a measurement first, under Results: it says which number is wanted"
                        .into(),
                );
            }
            ask["measure"] = json!(self.measure);
            ask["goal"] = json!(numbered("Wanted number", &self.goal)?);
            return Ok(("sim.seek", ask));
        }
        ask["signals"] = json!(signals);
        if self.repeat == 1 {
            if let (Value::Object(ask), Value::Object(vary)) = (&mut ask, self.vary[0].ask(p)?) {
                ask.extend(vary);
            }
            if self.two {
                ask["second"] = self.vary[1].ask(p)?;
            }
            return Ok(("sim.sweep", ask));
        }
        ask["runs"] = json!(positive("Runs", &self.random[0])? as u64);
        ask["seed"] = json!(numbered("Seed", &self.random[1])?.max(0.0) as u64);
        ask["distribution"] = json!(["gaussian", "uniform"][self.uniform.min(1)]);
        Ok(("sim.monte_carlo", ask))
    }
}

/// The parts with the card of a model, by designator.
fn modelled(p: &Project) -> Vec<String> {
    let all = p.sheets.values().flat_map(|s| s.symbols.values());
    let card = |y: &&cc_model::Symbol| {
        let model = p.parts.get(&y.part).and_then(|q| q.spice.as_ref());
        model.is_some_and(|m| m.card.as_ref().is_some_and(|c| !c.trim().is_empty()))
    };
    let mut out: Vec<String> = all.filter(card).map(|y| y.designator.clone()).collect();
    out.sort_unstable();
    out.dedup();
    out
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
    pick_of(ui, label, &names, now)
}
/// The same, but what is gone stays until the user takes another one.
fn pick_named(ui: &mut Ui, label: &str, options: &[String], now: &mut String, stay: bool) {
    let gone = Some(now.clone()).filter(|n| !options.iter().any(|o| o.eq_ignore_ascii_case(n)));
    let gone = gone.filter(|n| stay || !n.is_empty());
    let all: Vec<&str> = options.iter().chain(&gone).map(String::as_str).collect();
    pick_of(ui, label, &all, now);
    if let Some(n) = gone.as_ref().filter(|n| *n == now && !n.is_empty()) {
        let text = format!("{n} is not in the schematic. Choose another one.");
        dock::note(ui, Tone::Error, &text);
    }
}
fn pick_of(ui: &mut Ui, label: &str, names: &[&str], now: &mut String) -> bool {
    let at = names.iter().position(|n| n.eq_ignore_ascii_case(now));
    let mut i = at.unwrap_or_default();
    let changed = forms::choice_row(ui, label, names, &mut i);
    if let Some(n) = names.get(i) {
        *now = (*n).into();
    }
    changed
}
/// A list this long is typed instead of scrolled.
const LIST: usize = 30;
fn net(ui: &mut Ui, nets: &[String], now: &mut String, stay: bool) {
    if nets.len() > LIST {
        forms::figure_row(ui, "Output net", now);
    } else if nets.is_empty() {
        dock::note(ui, Tone::Warning, "The schematic has no net to measure.");
    } else {
        pick_named(ui, "Output net", nets, now, stay);
    }
}

pub fn show(ui: &mut Ui, sim: &mut Sim, p: &Project) {
    let nets = &sim.nets.1;
    let f = &mut sim.form;
    // An empty name is filled in, but not in an analysis that somebody stored.
    let stay = f.problem.is_some();
    dock::rows(ui, |ui| {
        forms::choice_row(ui, "Analysis", &KINDS.map(|k| k.1), &mut f.kind);
        if matches!(f.kind, 4 | 5) {
            net(ui, nets, &mut f.output, stay);
        }
        if matches!(f.kind, 3..=5) {
            let sources = parts(p, "VI");
            if sources.is_empty() {
                dock::note(ui, Tone::Warning, "The schematic has no source.");
            } else {
                pick_named(ui, "Source", &sources, &mut f.dc[0], stay);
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
        if let Some(e) = &f.problem {
            dock::note(ui, Tone::Error, e);
        } else if let Err(e) = f.analysis() {
            dock::note(ui, Tone::Error, &e);
        }
    });
    dock::section(ui, "Repeat", |ui| {
        forms::choice_row(ui, "Runs", &REPEAT, &mut f.repeat);
        if f.repeat == 1 {
            f.vary[0].show(ui, p, true);
            forms::check_row(ui, "Vary a second value too", &mut f.two);
            if f.two {
                ui.push_id("second", |ui| f.vary[1].show(ui, p, true));
            }
        } else if f.repeat == 3 {
            f.vary[0].show(ui, p, false);
            let names: Vec<String> = p.measurements.iter().map(|m| m.name.clone()).collect();
            if !names.is_empty() {
                pick(ui, "Measurement", &names, &mut f.measure);
                forms::figure_row(ui, "Wanted number", &mut f.goal);
            }
        } else if f.repeat == 4 {
            net(ui, nets, &mut f.output, stay);
        } else if f.repeat == 2 {
            forms::figure_row(ui, "Number of runs", &mut f.random[0]);
            forms::figure_row(ui, "Seed", &mut f.random[1]);
            let spreads = ["Normal, 3 sigma", "Uniform"];
            forms::choice_row(ui, "Distribution", &spreads, &mut f.uniform);
            let text = "Parts vary by their field \"tolerance\"; without it resistors by 1 %, capacitors by 10 % and inductors by 20 %.";
            dock::note(ui, Tone::Plain, text);
        }
        if f.repeat > 0
            && let Err(e) = f.request(p, &[])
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_stored_number_is_shown_as_people_write_it() {
        for (v, want) in [
            (1e-5, "10u"),
            (3e-7, "300n"),
            (2.5e-3, "2.5m"),
            (1e6, "1meg"),
            (0.0, "0"),
        ] {
            assert_eq!(text(v), want);
            assert_eq!(number(want), Some(v));
        }
        for v in [1.0 / 3.0, 1.2345678901234567e-9] {
            assert_eq!(number(&text(v)), Some(v));
        }
    }
}
