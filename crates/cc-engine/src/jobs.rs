//! Fabrication notes, and named sets of outputs that are written with one command and compared with the last time.
use crate::outputs::{self, State, write_folder};
use crate::run::{Res, bad, board, board_mut, err, failed, params, parse};
use crate::{Access, CommandSpec, Effect};
use cc_model::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

params! {
    FabP { surface: Option<String>, silk: Option<String>, class: Option<u8>, impedance: Option<Vec<ImpedanceP>>, notes: Option<String> }
    ImpedanceP { class: ClassId, ohms: f64, tolerance: Option<f64>, #[serde(default)] pair: bool }
    SetP { name: String, what: Option<BTreeSet<Output>>, variant: Option<String>, folder: Option<String>, new_name: Option<String> }
    NameP { name: String }
    RunP { name: String, path: PathBuf, #[serde(default)] overwrite: bool, #[serde(default)] force: bool }
}
pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "fab.set",
        label: "Set fabrication notes",
        icon: "layer",
        shortcut: None,
        effect: Effect::Edit,
        input: r#"{"type":"object","description":"What the maker of the board is told beside its layers; what is left out stays, none removes it. It is in the README, the PDF, IPC-2581 and ODB++. The answer has every line as the maker reads it. Mask colour and vias: board.finish","properties":{"surface":{"enum":["none","hasl","lead_free_hasl","enig","hard_gold","osp","immersion_silver","immersion_tin"]},"silk":{"enum":["none","white","black","yellow"]},"class":{"type":"integer","minimum":0,"maximum":3,"description":"Class 1, 2 or 3 of IPC-6012; 0 removes it"},"impedance":{"type":"array","description":"Replaces the whole list; [] removes it","items":{"type":"object","properties":{"class":{"type":"string","description":"Id of a net class"},"ohms":{"type":"number"},"tolerance":{"type":"number","description":"Plus and minus in percent; the default is 10"},"pair":{"type":"boolean","description":"Differential"}},"required":["class","ohms"],"additionalProperties":false}},"notes":{"type":"string","description":"One note in each line"}},"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "job.set",
        label: "Set output job",
        icon: "gerber",
        shortcut: None,
        effect: Effect::Edit,
        input: r#"{"type":"object","description":"Adds a named set of outputs, or changes the one of that name; what is left out stays","properties":{"name":{"type":"string"},"what":{"type":"array","items":{"enum":["gerber","ipc2581","odb","ipc356","bom_csv","bom_html","pick_place","schematic_pdf","board_pdf","step","kicad_pcb","panel"]}},"variant":{"type":"string","description":"Name of a variant; empty for the base design"},"folder":{"type":"string","description":"Below the folder that export.job is given; {project}, {job}, {revision}, {variant} and {date} are filled in. The default is {project}-{revision}/{job}"},"new_name":{"type":"string"}},"required":["name"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "job.remove",
        label: "Remove output job",
        icon: "delete",
        shortcut: None,
        effect: Effect::Edit,
        input: r#"{"type":"object","properties":{"name":{"type":"string"}},"required":["name"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "export.job",
        label: "Run output job",
        icon: "gerber",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","description":"Writes the files of a job with a README. The answer and CHANGES.txt tell which layers, parts, nets, terms of the order (title block, fabrication notes, stackup, panel) and other files differ from the last run of this job below the same path","properties":{"name":{"type":"string"},"path":{"type":"string","description":"The folder that the folder of the job is in"},"overwrite":{"type":"boolean"},"force":{"type":"boolean","description":"Export even if the board is not ready"}},"required":["name","path"],"additionalProperties":false}"#,
    },
];
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "fab.set" => parse(v).and_then(|q| fab(next, q)),
        "job.set" => parse(v).and_then(|q| set(next, q)),
        "job.remove" => parse(v).and_then(|q: NameP| {
            let i = find(next, &q.name)?;
            Arc::make_mut(next).jobs.remove(i);
            Ok(json!({}))
        }),
        "export.job" => parse(v).and_then(|q| export(next, q, access)),
        _ => return None,
    })
}
/// A word of the model, or `None` for "none".
fn word<T: serde::de::DeserializeOwned>(field: &str, given: &str) -> Res<Option<T>> {
    if given == "none" {
        return Ok(None);
    }
    let v = serde_json::from_value(json!(given));
    v.map(Some).map_err(|e| bad(field, format!("{e}, or none")))
}
fn fab(next: &mut Arc<Project>, q: FabP) -> Res<Value> {
    let mut f = next.fabrication.clone();
    if let Some(s) = &q.surface {
        f.surface = word("surface", s)?;
        if let Some(s) = f.surface {
            // The pads look like it.
            board_mut(next)?.finish.pads = Some(s.pads());
        }
    }
    if let Some(s) = &q.silk {
        f.silk = word("silk", s)?;
    }
    match q.class {
        Some(n @ 0..=3) => f.class = Some(n).filter(|n| *n > 0),
        Some(n) => {
            return Err(bad(
                "class",
                format!("IPC-6012 has class 1, 2 and 3, not {n}"),
            ));
        }
        None => {}
    }
    if let Some(all) = q.impedance {
        f.impedance.clear();
        for i in all {
            if !next.classes.contains_key(&i.class) {
                return Err(bad(
                    "impedance",
                    "There is no net class with this id; class.set makes one",
                ));
            }
            let tolerance = i.tolerance.unwrap_or(10.0);
            if !(1.0..=1000.0).contains(&i.ohms) || !(0.1..=50.0).contains(&tolerance) {
                return Err(bad(
                    "impedance",
                    "ohms must be 1 to 1000 and tolerance 0.1 to 50 percent",
                ));
            }
            let new = Impedance {
                ohms: i.ohms,
                tolerance,
                pair: i.pair,
            };
            if f.impedance.insert(i.class, new).is_some() {
                return Err(bad("impedance", "A net class has one target"));
            }
        }
    }
    if let Some(s) = q.notes {
        if s.chars().count() > 4000 {
            return Err(bad("notes", "The notes have more than 4000 characters"));
        }
        f.notes = s.trim().into();
    }
    if f != next.fabrication {
        Arc::make_mut(next).fabrication = f;
    }
    let lines = cc_fab::fabrication(next).into_iter();
    let lines: Vec<String> = lines.map(|(k, v)| format!("{k}: {v}")).collect();
    Ok(json!({"lines": lines}))
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}
fn find(p: &Project, name: &str) -> Res<usize> {
    let hit = p.jobs.iter().position(|j| same(&j.name, name));
    hit.ok_or_else(|| {
        let all: Vec<&str> = p.jobs.iter().map(|j| j.name.as_str()).collect();
        let known = match all.len() {
            0 => "the project has none, job.set makes one".into(),
            _ => format!("there is {}", all.join(", ")),
        };
        bad("name", format!("There is no job {name:?}; {known}"))
    })
}
fn job_name(p: &Project, field: &str, name: &str, own: Option<usize>) -> Res<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(bad(field, "A job needs a name of 1 to 60 characters"));
    }
    let taken = |(i, j): (usize, &OutputJob)| Some(i) != own && same(&j.name, name);
    if p.jobs.iter().enumerate().any(taken) {
        return Err(bad(field, format!("There is a job {name:?} already")));
    }
    Ok(name.into())
}
fn set(next: &mut Arc<Project>, q: SetP) -> Res<Value> {
    let old = next.jobs.iter().position(|j| same(&j.name, &q.name));
    let mut job = match old {
        Some(i) => next.jobs[i].clone(),
        None => OutputJob {
            name: job_name(next, "name", &q.name, None)?,
            what: BTreeSet::new(),
            variant: None,
            folder: "{project}-{revision}/{job}".into(),
        },
    };
    if let Some(n) = &q.new_name {
        job.name = job_name(next, "new_name", n, old)?;
    }
    job.what = q.what.unwrap_or(job.what);
    if job.what.is_empty() {
        return Err(bad("what", "A job needs at least one kind of output"));
    }
    if let Some(v) = &q.variant {
        let hit = next.variants.iter().find(|(_, x)| same(&x.name, v));
        job.variant = match hit {
            _ if v.trim().is_empty() => None,
            Some((id, _)) => Some(*id),
            None => return Err(bad("variant", format!("There is no variant {v:?}"))),
        };
    }
    job.folder = q.folder.unwrap_or(job.folder);
    let shown = folder(next, &job)?;
    let p = Arc::make_mut(next);
    match old {
        Some(i) => p.jobs[i] = job,
        None => p.jobs.push(job),
    }
    Ok(json!({"folder": shown}))
}
/// The folder of a job with its words filled in, each part a name that every system allows.
pub fn folder(p: &Project, job: &OutputJob) -> Res<String> {
    let [y, m, d, ..] = cc_fab::now();
    let variant = match job.variant {
        None => "base",
        Some(id) => p
            .variants
            .get(&id)
            .map(|v| v.name.as_str())
            .ok_or_else(|| failed(format!("The variant of the job {:?} is gone", job.name)))?,
    };
    let revision = p.info.get("revision").map_or("", |r| r.trim());
    let date = format!("{y:04}-{m:02}-{d:02}");
    let words = [
        ("{project}", cc_fab::title(p)),
        ("{job}", &job.name),
        (
            "{revision}",
            if revision.is_empty() { "0" } else { revision },
        ),
        ("{variant}", variant),
        ("{date}", &date),
    ];
    let mut parts = Vec::new();
    for part in job.folder.split(['/', '\\']) {
        let mut out = String::new();
        let mut rest = part;
        while let Some(i) = rest.find('{') {
            out += &rest[..i];
            rest = &rest[i..];
            let word = words.iter().find(|w| rest.starts_with(w.0));
            let (key, value) = word.ok_or_else(|| {
                let all: Vec<&str> = words.iter().map(|w| w.0).collect();
                bad(
                    "folder",
                    format!("{rest:?} is not one of {}", all.join(", ")),
                )
            })?;
            out += value;
            rest = &rest[key.len()..];
        }
        out += rest;
        if out.trim().is_empty() {
            return Err(bad("folder", "The folder has an empty part"));
        }
        parts.push(outputs::safe_name(&out));
    }
    Ok(parts.join("/"))
}

const RECORD: &str = "export.json";
/// What a run is compared by.
#[derive(serde::Serialize, serde::Deserialize)]
struct Record {
    project: String,
    job: String,
    revision: String,
    /// UTC.
    date: String,
    /// Milliseconds since 1970: two runs in one second have an order too.
    #[serde(default)]
    stamp: u64,
    layers: BTreeMap<String, String>,
    /// Field by field: `value`, `place` and what else the parts list has.
    parts: BTreeMap<String, BTreeMap<String, String>>,
    nets: BTreeMap<String, BTreeSet<String>>,
    /// What the order depends on: title block, fabrication notes, stackup and panel. Records from before have none.
    #[serde(default)]
    order: Option<BTreeMap<String, String>>,
    /// Every file that was written but the layers above, without the time in it.
    #[serde(default)]
    files: Option<BTreeMap<String, String>>,
}
/// Dates with a time are masked: they are those of the export. Archives are compared by what is in them.
fn lasting(bytes: &[u8]) -> String {
    if let Some(all) = cc_fab::untar(bytes) {
        let all = all.iter().map(|(n, b)| format!("{n} {}\n", lasting(b)));
        return print(all.collect::<String>().as_bytes());
    }
    const TIMES: [&[u8]; 2] = [b"0000-00-00T00:00:00", b"00000000.000000"];
    let mut out = bytes.to_vec();
    for t in TIMES {
        let fits = |(b, k): (&u8, &u8)| {
            if *k == b'0' {
                b.is_ascii_digit()
            } else {
                b == k
            }
        };
        let mut i = 0;
        while let Some(part) = out.get_mut(i..i + t.len()) {
            if part.iter().zip(t).all(fits) {
                part.copy_from_slice(t);
            }
            i += 1;
        }
    }
    print(&out)
}
/// FNV-1a: only to tell whether a file is the same, the one of the standard library may change.
fn print(bytes: &[u8]) -> String {
    let mix = |h: u64, b: &u8| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
    format!("{:016x}", bytes.iter().fold(0xcbf2_9ce4_8422_2325, mix))
}
fn record(p: &Project, job: &str) -> Res<Record> {
    let b = board(p)?;
    let layers = cc_fab::gerbers(p).map_err(failed)?;
    // By every column, so that a part has only its own cells and not those of its line.
    let columns = cc_fab::bom(p, &[]).map_err(failed)?.columns;
    let table = cc_fab::bom(p, &columns).map_err(failed)?;
    let mut parts: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for l in &table.lines {
        for d in &l.designators {
            let part = parts.entry(d.clone()).or_default();
            let cells = table.columns.iter().zip(&l.cells);
            part.extend(cells.map(|(k, v)| (k.to_lowercase(), v.clone())));
            part.insert("fitted".into(), l.fitted.to_string());
        }
    }
    let mut nets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for f in b.footprints.values().filter(|f| !cc_fab::bare(f)) {
        let side = if f.back { "bottom" } else { "top" };
        let (x, y) = (f.at.x.to_mm(), -f.at.y.to_mm());
        let angle = cc_fab::placed_angle(f);
        let place = format!("{x}, {y} mm, {angle} degrees, {side}");
        let part = parts.entry(f.designator.clone()).or_default();
        part.insert("place".into(), place);
        for (pin, net) in f.nets.iter().filter(|n| !n.1.0.is_empty()) {
            let pins = nets.entry(net.0.clone()).or_default();
            pins.insert(format!("{}-{pin}", f.designator));
        }
    }
    let [y, mo, d, h, mi, s] = cc_fab::now();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let stamp = stamp.map_or(0, |d| d.as_millis());
    Ok(Record {
        stamp: u64::try_from(stamp).unwrap_or(0),
        project: cc_fab::title(p).into(),
        job: job.into(),
        revision: p.info.get("revision").cloned().unwrap_or_default(),
        date: format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}"),
        layers: layers.iter().map(|(n, b)| (n.clone(), print(b))).collect(),
        parts,
        nets,
        order: Some(order(p)),
        files: None,
    })
}
fn order(p: &Project) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut add = |name: String, text: String| {
        let old = out.entry(name).or_default();
        if !old.is_empty() {
            old.push_str("; ");
        }
        old.push_str(&text);
    };
    for (k, v) in p.info.iter().filter(|i| !i.1.trim().is_empty()) {
        add(format!("Title block, {k}"), v.trim().into());
    }
    for (k, v) in cc_fab::fabrication(p) {
        add(k.into(), v);
    }
    let stack = cc_fab::stackup(p);
    for l in &stack {
        let e = l
            .epsilon_r
            .map_or(String::new(), |e| format!(", permittivity {e}"));
        add(
            format!("Stackup, {}", l.name),
            format!("{} mm{e}", l.thickness.to_mm()),
        );
    }
    let names: Vec<&str> = stack.iter().map(|l| l.name.as_str()).collect();
    add("Order of the stackup".into(), names.join(", "));
    let Some(q) = p.panel else { return out };
    let mm = |v: Nm| format!("{} mm", v.to_mm());
    let r = q.rails;
    let mut rows = vec![
        ("columns", q.columns.to_string()),
        ("rows", q.rows.to_string()),
        ("gap", mm(q.gap)),
        ("top rail", mm(r.top)),
        ("bottom rail", mm(r.bottom)),
        ("left rail", mm(r.left)),
        ("right rail", mm(r.right)),
        ("every second board turned", q.turn.to_string()),
        ("tooling holes", mm(q.tooling)),
        ("fiducials", q.fiducials.to_string()),
        ("text", q.text.to_string()),
    ];
    let t = q.tabs;
    rows.push(match q.separation {
        Separation::VScore => ("separation", "V-score".into()),
        Separation::Tabs => (
            "separation",
            format!(
                "{} tabs of {} on a side, holes {} every {}",
                t.count,
                mm(t.width),
                mm(t.hole),
                mm(t.pitch)
            ),
        ),
    });
    for (k, v) in rows {
        add(format!("Panel, {k}"), v);
    }
    out
}
/// The newest record of this job below the folder.
fn last(access: &Access, dir: &Path, new: &Record) -> Option<Record> {
    let mut best: Option<Record> = None;
    let mut open = vec![(dir.to_path_buf(), 0)];
    let mut seen = 0;
    while let Some((dir, depth)) = open.pop() {
        for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            seen += 1;
            // shortcut: stops after 20,000 entries, enough until somebody exports into a home folder
            if seen > 20_000 {
                return best;
            }
            let Ok(kind) = f.file_type() else { continue };
            if kind.is_dir() && depth < 6 {
                open.push((f.path(), depth + 1));
            }
            let small = || f.metadata().is_ok_and(|m| m.len() < 32 << 20);
            if !kind.is_file() || f.file_name() != RECORD || !small() {
                continue;
            }
            let Ok(path) = access.check(&f.path()) else {
                continue;
            };
            let text = std::fs::read_to_string(path).unwrap_or_default();
            let Ok(r) = serde_json::from_str::<Record>(&text) else {
                continue;
            };
            let ours = r.project == new.project && same(&r.job, &new.job);
            if ours && best.as_ref().is_none_or(|b| b.stamp < r.stamp) {
                best = Some(r);
            }
        }
    }
    best
}
/// One sentence for everything that is not the same. What nothing else explains is still among the files.
fn changes(old: &Record, new: &Record) -> [(&'static str, Vec<String>); 5] {
    /// Every name of the two, with what each has for it.
    fn both<'a, T>(
        a: &'a BTreeMap<String, T>,
        b: &'a BTreeMap<String, T>,
    ) -> Vec<(&'a String, Option<&'a T>, Option<&'a T>)> {
        let names: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
        let all = names.into_iter();
        all.map(|n| (n, a.get(n), b.get(n))).collect()
    }
    let layers = both(&old.layers, &new.layers).into_iter();
    let layers = layers.filter(|(_, a, b)| a != b).map(|(n, a, b)| {
        let name = match outputs::about(&format!("gerber/{n}")) {
            text if text.is_empty() => n.clone(),
            text => text,
        };
        let how = match (a, b) {
            (None, _) => "new",
            (_, None) => "gone",
            _ => "changed",
        };
        format!("{name}: {how}")
    });
    let mut parts = Vec::new();
    for (name, a, b) in both(&old.parts, &new.parts) {
        let (Some(a), Some(b)) = (a, b) else {
            let how = if a.is_none() { "new" } else { "gone" };
            parts.push(format!("{name}: {how}"));
            continue;
        };
        for (field, a, b) in both(a, b) {
            let [a, b] = [a, b].map(|v| v.map_or("", String::as_str));
            if a == b {
                continue;
            }
            parts.push(match (field.as_str(), a, b) {
                ("fitted", _, "true") => format!("{name}: fitted now"),
                ("fitted", _, _) => format!("{name}: not fitted any more"),
                (_, "", b) => format!("{name}: {field} {b} is new"),
                (_, a, "") => format!("{name}: {field} {a} is gone"),
                (_, a, b) => format!("{name}: {field} {a} is now {b}"),
            });
        }
    }
    let mut nets = Vec::new();
    let mut gone: Vec<(&String, &BTreeSet<String>)> = Vec::new();
    let mut fresh = Vec::new();
    for (name, a, b) in both(&old.nets, &new.nets) {
        match (a, b) {
            (Some(a), Some(b)) => {
                let list = |x: &BTreeSet<String>, y: &BTreeSet<String>| {
                    x.difference(y).cloned().collect::<Vec<_>>().join(", ")
                };
                let (more, less) = (list(b, a), list(a, b));
                for (pins, how) in [(more, "now also"), (less, "no longer")] {
                    if !pins.is_empty() {
                        nets.push(format!("{name}: {how} {pins}"));
                    }
                }
            }
            (Some(a), None) => gone.push((name, a)),
            (None, Some(b)) => fresh.push((name, b)),
            (None, None) => {}
        }
    }
    for (name, pins) in fresh {
        // The same pins under another name are not a new connection.
        let hit = gone.iter().position(|g| g.1 == pins);
        nets.push(match hit.map(|i| gone.remove(i)) {
            Some((old, _)) => format!("{old}: is now called {name}"),
            None => {
                let pins: Vec<&str> = pins.iter().map(String::as_str).collect();
                format!("{name}: new, {}", pins.join(", "))
            }
        });
    }
    nets.extend(gone.iter().map(|(name, _)| format!("{name}: gone")));
    let unknown = || vec!["not known, the last export did not write it down".to_owned()];
    let order = match (&old.order, &new.order) {
        (Some(a), Some(b)) => {
            let all = both(a, b).into_iter().filter(|(_, a, b)| a != b);
            let line = |(k, a, b): (&String, Option<&String>, Option<&String>)| match (a, b) {
                (Some(a), Some(b)) => format!("{k}: {a} is now {b}"),
                (None, Some(b)) => format!("{k}: {b} is new"),
                (a, _) => format!("{k}: {} is gone", a.map_or("", String::as_str)),
            };
            all.map(line).collect()
        }
        _ => unknown(),
    };
    let files = match (&old.files, &new.files) {
        (Some(a), Some(b)) => {
            let all = both(a, b).into_iter().filter(|(_, a, b)| a != b);
            all.map(|(n, a, b)| {
                let how = match (a, b) {
                    (None, _) => "new",
                    (_, None) => "gone",
                    _ => "changed",
                };
                format!("{n}: {how}")
            })
            .collect()
        }
        _ => unknown(),
    };
    [
        ("Layers", layers.collect()),
        ("Parts", parts),
        ("Nets", nets),
        ("Order", order),
        ("Other files", files),
    ]
}
fn since(old: &Record) -> String {
    let revision = match old.revision.trim() {
        "" => "the export".into(),
        r => format!("revision {r}"),
    };
    format!("{revision} of {} UTC", old.date)
}
fn export(p: &Project, q: RunP, access: &Access) -> Res<Value> {
    let job = p.jobs[find(p, &q.name)?].clone();
    let sub = folder(p, &job)?;
    // As if this variant were the active one.
    let mut own = p.clone();
    own.active_variant = job.variant;
    let own = Arc::new(own);
    let shown = crate::variants::output("export.all", &own).unwrap_or(own);
    let p: &Project = &shown;
    board(p)?;
    let mut new = record(p, &job.name)?;
    let drc = cc_drc::Drc::new(p);
    let state = State::of(p, &drc, access)?;
    if !q.force {
        state.ready()?;
    }
    let base = access.check(&q.path)?;
    let old = last(access, &base, &new);
    let (mut files, mut left_out) = outputs::make(p, &drc, &job.what, q.force, access)?;
    left_out.sort();
    let mut told = json!(null);
    // Before the file with the changes is there: the list in the README would differ by it.
    let readme = outputs::readme(p, &drc, &files, &left_out, &state)?;
    let mut prints: BTreeMap<String, String> = files
        .iter()
        // Those of the single board are the layers.
        .filter(|f| !f.0.starts_with("gerber/"))
        .map(|(n, b)| (n.clone(), lasting(b)))
        .collect();
    prints.insert("README.txt".into(), lasting(readme.as_bytes()));
    new.files = Some(prints);
    if let Some(old) = &old {
        let all = changes(old, &new);
        let mut text = format!("What changed since {}\r\n", since(old));
        for (title, lines) in &all {
            text += &format!("\r\n{title}\r\n");
            if lines.is_empty() {
                text += "  no change\r\n";
            }
            for l in lines {
                text += &format!("  {}\r\n", l.replace(char::is_control, " "));
            }
        }
        let [layers, parts, nets, order, other] = all.map(|a| a.1);
        told = json!({"since": since(old), "layers": layers, "parts": parts, "nets": nets, "order": order, "files": other});
        files.push(("CHANGES.txt".into(), text.into_bytes()));
    }
    let text = outputs::readme(p, &drc, &files, &left_out, &state)?;
    files.push(("README.txt".into(), text.into_bytes()));
    let text = serde_json::to_string_pretty(&new).map_err(|e| failed(e.to_string()))?;
    files.push((RECORD.into(), text.into_bytes()));
    if access.cancel.is_cancelled() {
        return Err(err("cancelled", "Cancelled"));
    }
    let dir = access.check(&base.join(&sub))?;
    let mut out = write_folder(access, &dir, files, outputs::FOLDERS, q.overwrite)?;
    out["folder"] = json!(dir);
    out["left_out"] = json!(left_out);
    out["changes"] = told;
    state.tell(&mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;

    fn routed() -> Session {
        let mut s = Session::new(samples::divider());
        s.execute("route.auto", &json!({})).unwrap();
        s
    }
    #[test]
    fn the_notes_for_the_maker_reach_the_outputs() {
        let mut s = routed();
        let net = s.project().board.iter().flat_map(|b| b.tracks.values());
        let net = net.filter_map(|t| t.net.clone()).next().unwrap().0;
        let class = json!({"name": "Clock", "nets": [net], "limits": {}});
        let class = s.execute("class.set", &class).unwrap()["id"].clone();
        let depth = s.undo_depth();
        let all = json!({"surface": "enig", "silk": "black", "class": 2, "notes": " No X-outs\n", "impedance": [{"class": class, "ohms": 50}]});
        let v = s.execute("fab.set", &all).unwrap();
        assert_eq!(s.undo_depth(), depth + 1);
        let finish = &s.project().board.as_ref().unwrap().finish;
        assert_eq!(finish.pads, Some(PadFinish::Gold));
        let text = v["lines"].to_string();
        for line in [
            "ENIG",
            "Silkscreen: Black",
            "class 2",
            "Note: No X-outs",
            "Clock: 50 Ohm +/-10 %",
        ] {
            assert!(text.contains(line), "{line}: {text}");
        }
        let was = s.project().clone();
        for (wrong, field) in [
            (json!({"surface": "chrome"}), "surface"),
            (json!({"class": 4}), "class"),
            (
                json!({"impedance": [{"class": ClassId(9), "ohms": 50}]}),
                "impedance",
            ),
            (
                json!({"impedance": [{"class": class, "ohms": 0}]}),
                "impedance",
            ),
        ] {
            let e = s.execute("fab.set", &wrong).unwrap_err();
            assert_eq!(
                (&*e.code, e.field.as_deref()),
                ("invalid_params", Some(field))
            );
        }
        assert_eq!(*s.project(), was);
        let dir = std::env::temp_dir().join(format!("cc-fab-notes-{}", std::process::id()));
        s.execute("export.all", &json!({"path": dir})).unwrap();
        let readme = std::fs::read_to_string(dir.join("README.txt")).unwrap();
        assert!(readme.contains("Surface finish:     ENIG"), "{readme}");
        assert!(readme.contains("Quality:            IPC-6012 class 2\r\n"));
        std::fs::remove_dir_all(dir).unwrap();
        s.execute(
            "fab.set",
            &json!({"surface": "none", "class": 0, "silk": "none", "notes": "", "impedance": []}),
        )
        .unwrap();
        assert!(s.project().fabrication.is_default());
    }
    #[test]
    fn a_job_runs_and_tells_what_changed() {
        let dir = std::env::temp_dir().join(format!("cc-jobs-{}", std::process::id()));
        let mut s = routed();
        s.execute("project.set_info", &json!({"fields": {"revision": "A"}}))
            .unwrap();
        let lite = json!({"name": "Lite"});
        let lite = s.execute("variant.set", &lite).unwrap()["id"].clone();
        let r1 = s
            .project()
            .symbols()
            .find(|x| x.1.designator == "R1")
            .unwrap()
            .0;
        let off = json!({"id": lite, "symbols": [r1], "fitted": false});
        s.execute("variant.assign", &off).unwrap();
        let what = json!(["gerber", "pick_place", "ipc356"]);
        for (wrong, field) in [
            (json!({"name": "Fab"}), "what"),
            (
                json!({"name": "Fab", "what": what, "folder": "{when}"}),
                "folder",
            ),
            (
                json!({"name": "Fab", "what": what, "folder": "a//b"}),
                "folder",
            ),
            (
                json!({"name": "Fab", "what": what, "variant": "Pro"}),
                "variant",
            ),
            (json!({"name": " ", "what": what}), "name"),
        ] {
            let e = s.execute("job.set", &wrong).unwrap_err();
            assert_eq!(e.field.as_deref(), Some(field), "{e:?}");
        }
        let v = s
            .execute("job.set", &json!({"name": "Fab", "what": what}))
            .unwrap();
        assert_eq!(v["folder"], "divider-A/Fab");
        // The folder cannot lead out of the one that is given.
        let v = s.execute(
            "job.set",
            &json!({"name": "Lite", "what": what, "variant": "lite", "folder": "../{variant}"}),
        );
        assert_eq!(v.unwrap()["folder"], "__/Lite");
        let e = s
            .execute("job.set", &json!({"name": "Lite", "new_name": "fab"}))
            .unwrap_err();
        assert!(e.message.contains("already"));

        let go = |s: &mut Session, name: &str| {
            s.execute("export.job", &json!({"name": name, "path": dir}))
        };
        let v = go(&mut s, "fab").unwrap();
        assert_eq!(v["changes"], json!(null));
        let out = dir.join("divider-A/Fab");
        let files = v["files"].to_string();
        assert!(
            files.contains("gerber/edge.gbr") && !files.contains("bom"),
            "{files}"
        );
        let list = |d: &Path, f: &str| std::fs::read_to_string(d.join(f)).unwrap();
        assert!(list(&out, "assembly/pick-and-place.csv").contains("R1,"));
        assert_eq!(go(&mut s, "Fab").unwrap_err().code, "exists");
        // The variant of the job counts, not the active one.
        go(&mut s, "Lite").unwrap();
        let lite = dir.join("__/Lite");
        assert!(!list(&lite, "assembly/pick-and-place-Lite.csv").contains("R1,"));

        // Nothing changed but the revision.
        s.execute("project.set_info", &json!({"fields": {"revision": "B"}}))
            .unwrap();
        let v = go(&mut s, "Fab").unwrap()["changes"].clone();
        assert!(
            v["since"].as_str().unwrap().starts_with("revision A of "),
            "{v}"
        );
        assert_eq!([&v["layers"], &v["parts"], &v["nets"]], [&json!([]); 3]);
        // A value, a place and with it the layers of that part.
        s.execute(
            "schematic.set_field",
            &json!({"id": r1, "key": "value", "value": "47k"}),
        )
        .unwrap();
        let mut p = (**s.project()).clone();
        let b = p.board.as_mut().unwrap();
        let f = b
            .footprints
            .values_mut()
            .find(|f| f.designator == "R2")
            .unwrap();
        f.at.x = f.at.x + Nm(100_000);
        let net = f.nets.values().next().unwrap().clone();
        let mut names: Vec<&mut NetName> = b
            .footprints
            .values_mut()
            .flat_map(|f| f.nets.values_mut())
            .collect();
        names
            .iter_mut()
            .filter(|n| ***n == net)
            .for_each(|n| **n = NetName("renamed".into()));
        let jobs = p.jobs.len();
        let mut s = Session::new(p);
        let v = s
            .execute(
                "export.job",
                &json!({"name": "Fab", "path": dir, "overwrite": true, "force": true}),
            )
            .unwrap();
        assert_eq!(jobs, 2);
        let v = &v["changes"];
        assert!(v["since"].as_str().unwrap().starts_with("revision B"));
        let text = v.to_string();
        assert!(
            text.contains("is now 47k") && text.contains("R2: place"),
            "{text}"
        );
        assert!(
            text.contains("Copper layer 1") && text.contains("is now called renamed"),
            "{text}"
        );
        let told = list(&dir.join("divider-B/Fab"), "CHANGES.txt");
        assert!(
            told.starts_with("What changed since revision B") && told.contains("R1: value "),
            "{told}"
        );
        // Outside of what an agent may read nothing is found and nothing is written.
        let access = Access {
            roots: Some(vec![dir.join("divider-A")]),
            ..Default::default()
        };
        let q = json!({"name": "Fab", "path": dir, "force": true, "overwrite": true});
        assert_eq!(
            s.execute_with("export.job", &q, &access).unwrap_err().code,
            "outside_allowed"
        );
        s.execute("job.remove", &json!({"name": "FAB"})).unwrap();
        let e = go(&mut s, "Fab").unwrap_err();
        assert!(e.message.contains("there is Lite"), "{e:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// Every list and both CAM formats have what one channel has of its own, whether it is in the box or separated.
    #[test]
    fn a_channel_with_a_value_of_its_own_reaches_every_output() {
        let dir = std::env::temp_dir().join(format!("cc-channel-out-{}", std::process::id()));
        let mut s = Session::new(Project::default());
        let mut run = |id: &str, v: Value| {
            let r = s.execute(id, &v);
            r.unwrap_or_else(|e| panic!("{id}: {e:?}"))
        };
        let at = |x: i64, y: i64| json!({"x": x * 1_270_000, "y": y * 1_270_000});
        run("project.new", json!({}));
        let q = json!({"name": "CH", "at": at(20, 20), "size": at(20, 20)});
        let sheet = run("schematic.sheet_add", q)["id"].clone();
        for (name, x) in [("R1", 20), ("R2", 40)] {
            let q = json!({"part": "R", "designator": name, "value": "10k", "at": at(x, 20), "sheet": sheet});
            run("schematic.place", q);
        }
        run(
            "schematic.net",
            json!({"name": "MID", "pins": ["R1.2", "R2.1"]}),
        );
        run(
            "schematic.sheet_set",
            json!({"sheet": sheet, "channels": 4}),
        );
        run(
            "channel.assign",
            json!({"symbols": ["R2_CH3"], "fields": {"value": "47k"}}),
        );
        run(
            "channel.assign",
            json!({"symbols": ["R1_CH2"], "fitted": false}),
        );
        run("board.update_from_schematic", json!({}));
        run(
            "board.outline",
            json!({"width": 80_000_000, "height": 60_000_000}),
        );
        for step in ["box", "apart"] {
            if step == "apart" {
                run("channel.separate", json!({"channel": "CH3"}));
            }
            let out = dir.join(step);
            std::fs::create_dir_all(&out).unwrap();
            for (id, name) in [
                ("export.bom", "bom.csv"),
                ("export.pick_place", "place.csv"),
                ("export.ipc2581", "b.xml"),
                ("export.odb", "odb"),
            ] {
                run(id, json!({"path": out.join(name)}));
            }
            let text = |n: &str| std::fs::read_to_string(out.join(n)).unwrap();
            // Seven of 10k, of which one is not fitted, and one of 47k.
            let bom = text("bom.csv");
            let line = bom.lines().find(|l| l.contains("47k")).unwrap();
            assert!(line.contains("R2_CH3") && !line.contains("R1_"), "{bom}");
            let place = text("place.csv");
            assert_eq!(place.lines().count(), 1 + 7, "{place}");
            assert!(place.contains("R2_CH3,47k,") && place.contains("R2_CH1,10k,"));
            assert!(!place.contains("R1_CH2"), "{place}");
            let xml = text("b.xml");
            let items = xml.split("<BomItem ").skip(1);
            let items = items.map(|i| i.split("</BomItem>").next().unwrap());
            let items: Vec<&str> = items.collect();
            let own = items.iter().find(|i| i.contains("\"47k\"")).unwrap();
            assert!(own.starts_with("OEMDesignNumberRef=\"47k_") && own.contains("quantity=\"1\""));
            assert!(own.contains("RefDes name=\"R2_CH3\"") && !own.contains("\"R2_CH1\""));
            assert_eq!(xml.matches("populate=\"false\"").count(), 1);
            let off = xml
                .lines()
                .find(|l| l.contains("populate=\"false\""))
                .unwrap();
            assert!(off.contains("\"R1_CH2\""), "{off}");
            let part = xml
                .lines()
                .find(|l| l.starts_with("<Component refDes=\"R2_CH3\""));
            assert!(part.unwrap().contains("part=\"47k_"), "{part:?}");
            // Every channel has a net of its own.
            assert_eq!(xml.matches("<LogicalNet name=\"CH").count(), 4);
            let odb = text("odb/steps/pcb/layers/comp_+_top/components");
            let part = |name: &str| {
                let all = odb.split("\nCMP ").skip(1);
                let mut hit = all.filter(|c| c.contains(&format!(" N {name} ")));
                hit.next().unwrap().to_owned()
            };
            assert!(part("R2_CH3").contains("PRP Value '47k'"), "{odb}");
            assert!(part("R2_CH1").contains("PRP Value '10k'"));
            let off = |name: &str| part(name).lines().next().unwrap().ends_with(",1");
            assert!(off("R1_CH2") && !off("R1_CH3"));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// Whatever the maker gets differently is told, and a run without a change tells nothing.
    #[test]
    fn everything_the_order_depends_on_is_compared() {
        let dir = std::env::temp_dir().join(format!("cc-jobs-order-{}", std::process::id()));
        let mut s = routed();
        s.execute(
            "panel.set",
            &json!({"separation": "tabs", "columns": 2, "rows": 1}),
        )
        .unwrap();
        let what: Vec<Output> = Output::ALL.iter().map(|o| o.0).collect();
        let q = json!({"name": "Con", "what": what, "folder": "nul/{job}"});
        let v = s.execute("job.set", &q).unwrap();
        assert_eq!(v["folder"], "_nul/_Con");
        let run = |s: &mut Session| {
            let q = json!({"name": "Con", "path": dir, "overwrite": true, "force": true});
            s.execute("export.job", &q).unwrap()["changes"].clone()
        };
        assert_eq!(run(&mut s), json!(null));
        // The clock in the files goes on by a second.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let none = json!([]);
        let v = run(&mut s);
        for k in ["layers", "parts", "nets", "order", "files"] {
            assert_eq!(v[k], none, "{k}: {v}");
        }
        let layers = |s: &Session, thick: i64| {
            let mut all = s.project().board.as_ref().unwrap().layers.clone();
            let core = all.iter_mut().find(|l| l.kind == LayerKind::Dielectric);
            core.unwrap().thickness = Nm(thick);
            json!({"layers": all})
        };
        let thin = layers(&s, 300_000);
        for (id, q, lines) in [
            (
                "board.finish",
                json!({"mask": "blue"}),
                vec!["Solder mask: Green is now Blue"],
            ),
            (
                "fab.set",
                json!({"class": 3}),
                vec!["Quality: IPC-6012 class 3 is new"],
            ),
            (
                "fab.set",
                json!({"class": 0}),
                vec!["Quality: IPC-6012 class 3 is gone"],
            ),
            (
                "panel.set",
                json!({"columns": 3, "rows": 3}),
                vec!["Panel, columns: 2 is now 3", "Panel, rows: 1 is now 3"],
            ),
            (
                "board.stackup",
                thin,
                vec!["Stackup, FR4: 1.51 mm, permittivity 4.5 is now 0.3 mm"],
            ),
            (
                "project.set_info",
                json!({"fields": {"revision": "B"}}),
                vec!["Title block, revision: B is new"],
            ),
        ] {
            s.execute(id, &q).unwrap();
            let v = run(&mut s);
            let text = v["order"].to_string();
            for l in lines {
                assert!(text.contains(l), "{l}: {v}");
            }
            assert_ne!(v["files"], none, "{id}");
        }
        let told = std::fs::read_to_string(dir.join("_nul/_Con/CHANGES.txt")).unwrap();
        assert!(
            told.contains("Order\r\n  Title block, revision: B is new"),
            "{told}"
        );
        // Nothing but the rules for KiCad knows this limit.
        let class = json!({"name": "Fine", "nets": ["in"], "limits": {"clearance": 100_000}});
        s.execute("class.set", &class).unwrap();
        let v = run(&mut s);
        assert_eq!(
            (&v["order"], &v["layers"], &v["parts"]),
            (&none, &none, &none)
        );
        assert!(v["files"].to_string().contains("kicad_pro: changed"), "{v}");
        // A record from before knows less, and says so.
        let path = dir.join("_nul/_Con").join(RECORD);
        let mut old: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for k in ["order", "files"] {
            old.as_object_mut().unwrap().remove(k);
        }
        std::fs::write(&path, old.to_string()).unwrap();
        let v = run(&mut s);
        assert!(
            v["order"][0].as_str().unwrap().starts_with("not known"),
            "{v}"
        );
        assert_eq!(v["layers"], none);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_change_is_told_of_the_part_that_has_it() {
        let mut s = routed();
        let id = |s: &Session, d: &str| {
            s.project()
                .symbols()
                .find(|x| x.1.designator == d)
                .unwrap()
                .0
        };
        let set = |s: &mut Session, d: &str, key: &str, value: &str| {
            let q = json!({"id": id(s, d), "key": key, "value": value});
            s.execute("schematic.set_field", &q).unwrap();
        };
        // One line of the parts list.
        set(&mut s, "R1", "value", "1k");
        set(&mut s, "R2", "value", "1k");
        let old = record(s.project(), "x").unwrap();
        set(&mut s, "R2", "Tolerance", "1 %");
        let new = record(s.project(), "x").unwrap();
        let [_, (_, parts), ..] = changes(&old, &new);
        assert_eq!(parts, ["R2: tolerance 1 % is new"]);
    }
}
