//! Searching and loading parts. Everything here runs on worker threads.
use cc_model::*;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// A background question of which only the newest answer counts.
pub(crate) struct Latest<T>(Option<Receiver<T>>);
impl<T> Default for Latest<T> {
    fn default() -> Self {
        Latest(None)
    }
}
impl<T: Send + 'static> Latest<T> {
    /// Forgets the question before this one, even if its answer comes later.
    pub fn ask(&mut self, ctx: &egui::Context, f: impl FnOnce() -> T + Send + 'static) {
        let (tx, rx) = channel();
        self.0 = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }
    pub fn poll(&mut self) -> Option<T> {
        let got = self.0.as_ref()?.try_recv();
        if !matches!(got, Err(TryRecvError::Empty)) {
            self.0 = None;
        }
        got.ok()
    }
    pub fn busy(&self) -> bool {
        self.0.is_some()
    }
}

/// Which parts a list shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Scope {
    All,
    /// Without the project's own parts.
    Installed,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Source {
    Project(PartId),
    Builtin,
    Installed,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    /// What `Event::Place` names.
    pub id: String,
    pub name: String,
    pub note: String,
    pub library: String,
    pub pins: u32,
    pub source: Source,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Request {
    pub query: String,
    pub family: Option<Family>,
    /// Only the parts with these ids.
    pub only: Option<Vec<String>>,
    pub scope: Scope,
    /// Size of the installed index: a new index makes a new request.
    pub ready: usize,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Family {
    R,
    C,
    L,
    Diode,
    Transistor,
    OpAmp,
    Regulator,
    Logic,
    Interface,
    Sensor,
    Mcu,
    Connector,
    Switch,
    Power,
}
impl Family {
    pub const ALL: [Family; 14] = [
        Family::R,
        Family::C,
        Family::L,
        Family::Diode,
        Family::Transistor,
        Family::OpAmp,
        Family::Regulator,
        Family::Logic,
        Family::Interface,
        Family::Sensor,
        Family::Mcu,
        Family::Connector,
        Family::Switch,
        Family::Power,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Family::R => "R",
            Family::C => "C",
            Family::L => "L",
            Family::Diode => "Diode",
            Family::Transistor => "Transistor",
            Family::OpAmp => "Op-amp",
            Family::Regulator => "Regulator",
            Family::Logic => "Logic",
            Family::Interface => "Interface",
            Family::Sensor => "Sensor",
            Family::Switch => "Switch",
            Family::Connector => "Connector",
            Family::Mcu => "MCU",
            Family::Power => "Power",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Family::R => "Resistors",
            Family::C => "Capacitors",
            Family::L => "Inductors",
            Family::Diode => "Diodes",
            Family::Transistor => "Transistors",
            Family::OpAmp => "Operational amplifiers",
            Family::Regulator => "Voltage regulators",
            Family::Logic => "Logic gates, shift registers, level shifters",
            Family::Interface => "USB, serial, CAN, I/O, converters and optocouplers",
            Family::Sensor => "Sensors",
            Family::Switch => "Buttons, switches and relays",
            Family::Connector => "Terminals, headers, USB and other connectors",
            Family::Mcu => "Microcontrollers and modules with one",
            Family::Power => "Power symbols",
        }
    }
    /// By designator prefix where that is enough, otherwise by library name.
    fn holds(self, prefix: &str, library: &str, note: &str) -> bool {
        match self {
            Family::R => matches!(prefix, "R" | "RN" | "RV"),
            Family::C => prefix == "C",
            Family::L => matches!(prefix, "L" | "FB"),
            Family::Diode => prefix == "D",
            Family::Transistor => prefix == "Q",
            Family::OpAmp => {
                library == "Amplifiers"
                    || library == "Amplifier_Operational"
                    || note.to_lowercase().contains("operational amplifier")
            }
            Family::Regulator => library.starts_with("Regulator"),
            Family::Connector => prefix == "J",
            Family::Mcu => {
                library.starts_with("MCU_") || library == "Microcontrollers" || library == "Modules"
            }
            Family::Logic => {
                library == "Logic"
                    || ["74x", "4xxx", "Logic_"]
                        .iter()
                        .any(|l| library.starts_with(l))
            }
            Family::Interface => ["Interface", "Analog_", "Isolator"]
                .iter()
                .any(|l| library.starts_with(l)),
            Family::Sensor => library.starts_with("Sensor"),
            Family::Switch => matches!(prefix, "SW" | "K"),
            Family::Power => prefix.starts_with("#PWR") || library == "power",
        }
    }
}
/// What the built-in parts are; the model has names only.
fn describe(name: &str) -> &'static str {
    match name {
        "R" => "Resistor",
        "C" => "Capacitor",
        "L" => "Inductor",
        "V" => "Voltage source",
        "I" => "Current source",
        "GND" => "Power symbol, ground",
        "VCC" => "Power symbol, positive supply",
        "1N4148" => "Signal diode",
        "LED" => "Light emitting diode",
        "2N3904" => "NPN transistor",
        "2N3906" => "PNP transistor",
        "NMOS" => "N-channel MOSFET",
        "OPAMP" => "Operational amplifier",
        _ => "",
    }
}
pub(crate) fn builtin() -> &'static [Part] {
    static ALL: std::sync::LazyLock<Vec<Part>> = std::sync::LazyLock::new(samples::parts);
    &ALL
}
/// A field by name; KiCad writes "Description", the built-in parts "value".
pub(crate) fn field<'a>(part: &'a Part, name: &str) -> &'a str {
    let mut all = part.fields.iter();
    all.find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map_or("", |(_, v)| v)
}
fn local(id: String, part: &Part, library: &str, source: Source) -> Row {
    let mut note = field(part, "description");
    if note.is_empty() {
        note = describe(&part.name);
    }
    Row {
        id,
        name: part.name.clone(),
        note: note.into(),
        library: library.into(),
        pins: part.pins.len() as u32,
        source,
    }
}
fn installed(e: &cc_library::Entry) -> Row {
    let (library, name) = e.id.split_once(':').unwrap_or(("", &e.id));
    Row {
        id: e.id.clone(),
        name: name.into(),
        note: e.description.clone(),
        // Our own parts say what they are instead.
        library: if e.group.is_empty() {
            library
        } else {
            &e.group
        }
        .into(),
        pins: e.pins,
        source: Source::Installed,
    }
}
/// The best name first, then project, built-in and installed parts in the order of the search. Without a query the
/// recently used parts come before everything else.
pub(super) fn rows(
    q: &Request,
    p: &Project,
    recent: &[String],
    index: Option<&cc_library::Index>,
) -> Vec<Row> {
    let asked = cc_library::Query::new(&q.query);
    let words: Vec<&str> = asked.words.split_whitespace().collect();
    let matches = |x: &Part, r: &Row| {
        let text = format!("{} {}", r.name, r.note).to_lowercase();
        let footprint = x.footprint.as_ref().map_or("", |f| &f.name);
        words.iter().all(|w| text.contains(w)) && asked.fits(r.pins, footprint, &[])
    };
    let fits = |prefix: &str, library: &str, note: &str| {
        q.family.is_none_or(|f| f.holds(prefix, library, note))
    };
    let mut out: Vec<Row> = Vec::new();
    if q.scope == Scope::All {
        let own = p.parts.iter().map(|(id, x)| {
            let row = local(String::from(*id), x, "This project", Source::Project(*id));
            (x, row)
        });
        out.extend(
            // A copy of one of our parts looks the same as the part itself, which stands below.
            own.filter(|(x, _)| {
                index.is_none()
                    || !x
                        .fields
                        .get("library")
                        .is_some_and(|l| cc_library::is_own(l))
            })
            .filter(|(x, r)| matches(x, r) && fits(&x.prefix, "", &r.note))
            .map(|(_, r)| r),
        );
    }
    let taken: Vec<String> = out.iter().map(|r| r.name.clone()).collect();
    // What comes with the program is in the index; the sources and symbols for the supply are only here.
    let fixed = builtin()
        .iter()
        .filter(|x| index.is_none() || cc_library::own_id(&x.name).is_none())
        .map(|x| (x, local(x.name.clone(), x, "Built in", Source::Builtin)));
    out.extend(
        fixed
            .filter(|(x, r)| {
                // Placing a built-in part copies it, so the project's copy already stands for it.
                !taken.contains(&r.name) && matches(x, r) && fits(&x.prefix, "", &r.note)
            })
            .map(|(_, r)| r),
    );
    if let Some(index) = index {
        let hits = index.search(&q.query, usize::MAX);
        out.extend(
            hits.into_iter()
                .filter(|e| {
                    let library = e.id.split(':').next().unwrap_or_default();
                    let library = if e.group.is_empty() {
                        library
                    } else {
                        &e.group
                    };
                    fits(&e.prefix, library, &e.description)
                })
                .map(installed),
        );
    }
    if let Some(only) = &q.only {
        out.retain(|r| only.contains(&r.id));
    }
    if words.is_empty() {
        // Stable: everything that was not used keeps its order.
        let rank = |r: &Row| recent.iter().position(|x| *x == r.id).unwrap_or(usize::MAX);
        out.sort_by_cached_key(rank);
    }
    if !words.is_empty() {
        // Enter takes the first one: the part of this name, one that starts so, then what the project has. Stable, so
        // the rest keeps the order of the search.
        let query = words.join(" ");
        out.sort_by_cached_key(|r| {
            let name = r.name.to_lowercase();
            match r.source {
                _ if name == query => 0,
                _ if name.starts_with(&query) => 1,
                Source::Project(_) => 2,
                _ => 3,
            }
        });
    }
    out
}

/// The selected part, ready to draw.
#[derive(Debug)]
pub(crate) struct Loaded {
    pub part: Part,
    pub datasheet: String,
    /// "Library:Footprint", or a plain name if it is not from an installed library.
    pub footprint: String,
    /// Installed footprints that fit the part.
    pub fits: Vec<String>,
}
/// Reads the part from the shared index, or takes it from the project or the built-in ones.
pub(crate) fn load(row: &Row, p: &Project, footprint: Option<&str>) -> Result<Loaded, String> {
    load_from(Some(&*cc_library::shared()), row, p, footprint)
}
pub(super) fn load_from(
    index: Option<&cc_library::Index>,
    row: &Row,
    p: &Project,
    footprint: Option<&str>,
) -> Result<Loaded, String> {
    let gone = || format!("{} is no longer there.", row.name);
    if row.source == Source::Installed {
        let index = index.ok_or("The installed libraries are not ready yet.")?;
        let part = index.part(&row.id, footprint)?;
        let entry = index.entry(&row.id);
        let own = entry.map_or(String::new(), |e| e.footprint.clone());
        let fits: Vec<String> = index
            .footprints_for(&row.id)
            .into_iter()
            .map(Into::into)
            .collect();
        let named = part.footprint.as_ref().map(|f| f.name.clone());
        return Ok(Loaded {
            datasheet: entry.map_or(String::new(), |e| e.datasheet.clone()),
            footprint: footprint
                .map(Into::into)
                .or(Some(own).filter(|x| !x.is_empty()))
                .or(named)
                .unwrap_or_default(),
            fits,
            part,
        });
    }
    let found = match row.source {
        Source::Project(id) => p.parts.get(&id),
        _ => builtin().iter().find(|x| x.name == row.id),
    };
    let mut part = found.ok_or_else(gone)?.clone();
    if let Some(f) = footprint {
        let index = index.ok_or("The installed libraries are not ready yet.")?;
        part.footprint = Some(index.footprint(f)?);
    }
    let named = part.footprint.as_ref().map(|f| f.name.clone());
    Ok(Loaded {
        datasheet: field(&part, "datasheet").into(),
        footprint: footprint.map(Into::into).or(named).unwrap_or_default(),
        fits: Vec::new(),
        part,
    })
}
