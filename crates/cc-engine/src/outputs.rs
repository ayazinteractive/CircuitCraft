//! Documents: PDF, BOM and the complete output folder.
use crate::run::{Res, bad, board, err, failed, params, parse};
use crate::{Access, CommandError, CommandSpec, Effect};
use cc_model::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "export.bom",
        label: "Export BOM",
        icon: "bom",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","properties":{"path":{"type":"string","description":"File to write; without it the CSV text is returned"},"format":{"enum":["csv","html"]},"group":{"type":"array","items":{"type":"string"},"description":"Fields that must be equal for parts to share a line; the default is value, footprint and part number"},"overwrite":{"type":"boolean"}},"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "export.pdf",
        label: "Export PDF",
        icon: "bom",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","properties":{"path":{"type":"string"},"what":{"enum":["schematic","board","both"]},"layers":{"type":"array","items":{"type":"integer"},"description":"Board layers, one page each; the assembly drawings are always added"},"overwrite":{"type":"boolean"}},"required":["path","what"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "export.pick_place",
        label: "Export pick and place",
        icon: "bom",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","properties":{"path":{"type":"string"},"overwrite":{"type":"boolean"}},"required":["path"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "export.ipc356",
        label: "Export test netlist",
        icon: "gerber",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","properties":{"path":{"type":"string","description":"IPC-D-356A file for the electrical test of the bare board"},"overwrite":{"type":"boolean"}},"required":["path"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "export.ipc2581",
        label: "Export IPC-2581",
        icon: "gerber",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","properties":{"path":{"type":"string","description":"One IPC-2581 revision C XML file with the whole board"},"overwrite":{"type":"boolean"}},"required":["path"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "export.odb",
        label: "Export ODB++",
        icon: "gerber",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","properties":{"path":{"type":"string","description":"A folder for the ODB++ job, or a file name that ends in .tgz for one archive"},"overwrite":{"type":"boolean"}},"required":["path"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "export.step",
        label: "Export STEP",
        icon: "view3d",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","properties":{"path":{"type":"string","description":"One STEP file (AP214, mm): the board from its lower left corner, z = 0 at its underside, and the 3D models of the fitted parts. The answer lists the parts that are missing in it"},"overwrite":{"type":"boolean"},"parts":{"type":"boolean","description":"false: the bare board; the default is true"},"vias":{"type":"boolean","description":"Also cut the holes of through vias; the default is false"}},"required":["path"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "export.all",
        label: "Export everything",
        icon: "gerber",
        shortcut: None,
        effect: Effect::File,
        input: r#"{"type":"object","properties":{"path":{"type":"string","description":"Folder for all output files"},"overwrite":{"type":"boolean"},"force":{"type":"boolean","description":"Export even with open DRC errors or unrouted connections"}},"required":["path"],"additionalProperties":false}"#,
    },
];

#[derive(Clone, Copy, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Csv,
    Html,
}
#[derive(Clone, Copy, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Schematic,
    Board,
    Both,
}
params! {
    BomP { path: Option<PathBuf>, format: Option<Format>, #[serde(default)] group: Vec<String>, #[serde(default)] overwrite: bool }
    PdfP { path: PathBuf, what: What, layers: Option<Vec<LayerId>>, #[serde(default)] overwrite: bool }
    PickP { path: PathBuf, #[serde(default)] overwrite: bool }
    StepP { path: PathBuf, #[serde(default)] overwrite: bool, parts: Option<bool>, #[serde(default)] vias: bool }
    AllP { path: PathBuf, #[serde(default)] overwrite: bool, #[serde(default)] force: bool }
}
/// Says for which parts the lists have no value, because only the board knows them.
pub(crate) fn unknown_parts(p: &Project) -> Option<String> {
    let mut all: Vec<&str> = cc_fab::without_symbol(p)
        .filter(|f| f.value.is_empty())
        .map(|f| f.designator.as_str())
        .collect();
    all.sort_unstable();
    let n = all.len();
    let first = all.iter().take(5).copied().collect::<Vec<_>>().join(", ");
    let more = if n > 5 { ", ..." } else { "" };
    (n > 0).then(|| {
        format!(
            "{n} parts have no symbol in the schematic and no value ({first}{more}); the lists have their designator and footprint, but no value and no part number"
        )
    })
}
fn listed(p: &Project, mut out: Value) -> Value {
    if let Some(text) = unknown_parts(p) {
        out["note"] = json!(text);
    }
    out
}
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "export.bom" => parse(v).and_then(|q| bom(q, next, access)),
        "export.pdf" => parse(v).and_then(|q| pdf(q, next, access)),
        "export.pick_place" => parse(v).and_then(|q: PickP| {
            board(next)?;
            let text = cc_fab::pick_place_csv(next);
            Ok(listed(
                next,
                one(access, &q.path, text.into_bytes(), q.overwrite)?,
            ))
        }),
        "export.ipc356" => parse(v).and_then(|q: PickP| {
            board(next)?;
            let text = cc_fab::ipc356(next).map_err(failed)?;
            one(access, &q.path, text.into_bytes(), q.overwrite)
        }),
        "export.ipc2581" => parse(v).and_then(|q: PickP| {
            board(next)?;
            let text = cc_fab::ipc2581(next).map_err(failed)?;
            one(access, &q.path, text.into_bytes(), q.overwrite)
        }),
        "export.odb" => parse(v).and_then(|q: PickP| odb(q, next, access)),
        "export.step" => parse(v).and_then(|q: StepP| {
            let made = step(next, board(next)?, access, q.parts != Some(false), q.vias)?;
            let missing: Vec<Value> = made.missing.iter().map(absent).collect();
            let mut out = one(access, &q.path, made.bytes, q.overwrite)?;
            out["parts"] = json!(made.parts);
            out["models"] = json!(made.models);
            out["missing"] = json!(missing);
            out["notes"] = json!(made.notes);
            out["size_mm"] = json!(made.size);
            out["origin"] = json!(made.origin);
            Ok(out)
        }),
        "export.all" => parse(v).and_then(|q| all(q, next, access)),
        _ => return None,
    })
}
fn bom(q: BomP, p: &Project, access: &Access) -> Res<Value> {
    let table = cc_fab::bom(p, &q.group).map_err(|e| bad("group", e))?;
    let Some(path) = &q.path else {
        if q.format == Some(Format::Html) {
            return Err(bad("path", "The html BOM is a file; pass a path for it"));
        }
        return Ok(listed(p, json!({"csv": table.csv()})));
    };
    let page = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("html"));
    let html = q.format.map_or(page, |f| f == Format::Html);
    let text = if html { table.html(p) } else { table.csv() };
    Ok(listed(
        p,
        one(access, path, text.into_bytes(), q.overwrite)?,
    ))
}
fn pdf(q: PdfP, p: &Project, access: &Access) -> Res<Value> {
    let layers = match (q.what, q.layers) {
        (What::Schematic, Some(_)) => {
            return Err(bad("layers", "A schematic has no layers; leave them out"));
        }
        (What::Schematic, None) => None,
        (_, given) => {
            board(p)?;
            Some(given.unwrap_or_else(|| cc_fab::board_layers(p)))
        }
    };
    let bytes = cc_fab::pdf(p, q.what != What::Board, layers.as_deref()).map_err(failed)?;
    one(access, &q.path, bytes, q.overwrite)
}
fn one(access: &Access, path: &Path, bytes: Vec<u8>, overwrite: bool) -> Res<Value> {
    let path = access.check(path)?;
    write_all(&[(path.clone(), bytes)], overwrite)?;
    Ok(json!({"file": path}))
}
/// `b` is the board of the project or its panel.
pub(crate) fn step(
    p: &Project,
    b: &Board,
    access: &Access,
    parts: bool,
    vias: bool,
) -> Res<cc_step::Export> {
    let off = cc_fab::not_fitted(p);
    let options = cc_step::Options {
        name: cc_fab::title(p),
        parts,
        vias,
        fitted: &|f| cc_fab::is_fitted(f, &off),
        locate: cc_library::model_file,
        cancel: &access.cancel,
    };
    let made = cc_step::export(b, &options);
    stop(access)?;
    made.map_err(failed)
}
fn absent(m: &cc_step::Missing) -> Value {
    json!({"designator": m.designator, "model": m.model, "reason": m.reason})
}
fn odb(q: PickP, p: &Project, access: &Access) -> Res<Value> {
    board(p)?;
    let archive = |e: &std::ffi::OsStr| e.eq_ignore_ascii_case("tgz");
    if q.path.extension().is_some_and(archive) {
        let bytes = cc_fab::odb_tgz(p).map_err(failed)?;
        return one(access, &q.path, bytes, q.overwrite);
    }
    let files = cc_fab::odb(p).map_err(failed)?;
    let dir = access.check(&q.path)?;
    let folders = ["fonts", "matrix", "misc", "steps", "symbols"];
    write_folder(access, &dir, files, &folders, q.overwrite)
}
/// Writes the files below the folder and names the others of ours that are already there: an old layer file next to the
/// new ones would be sent to the manufacturer with them. Everything in `folders` counts.
pub(crate) fn write_folder(
    access: &Access,
    dir: &Path,
    files: Vec<(String, Vec<u8>)>,
    folders: &[&str],
    overwrite: bool,
) -> Res<Value> {
    let names: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
    let files: Vec<(PathBuf, Vec<u8>)> = files
        .into_iter()
        // Each one again: a folder inside may be a link to somewhere else. A file that is a link is replaced, not followed.
        .map(|(name, bytes)| {
            let path = dir.join(name);
            let file = path.file_name().unwrap_or_default();
            let parent = access.check(path.parent().unwrap_or(dir))?;
            Ok((parent.join(file), bytes))
        })
        .collect::<Res<_>>()?;
    write_all(&files, overwrite)?;
    let known: std::collections::HashSet<&String> = names.iter().collect();
    let mut other = Vec::new();
    let mut open: Vec<(String, u8)> = folders.iter().map(|f| (f.to_string(), 0)).collect();
    while let Some((folder, depth)) = open.pop() {
        let found = std::fs::read_dir(dir.join(&folder)).into_iter().flatten();
        for f in found.flatten() {
            let name = format!("{folder}/{}", f.file_name().to_string_lossy());
            // The type of a link is not that of a folder, so links are not followed.
            if depth < 8 && f.file_type().is_ok_and(|t| t.is_dir()) {
                open.push((name, depth + 1));
            } else if !known.contains(&name) {
                other.push(name);
            }
        }
    }
    // Beside them in the folder only what we could have written: the rest belongs to somebody else.
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let end = Path::new(&name)
            .extension()
            .unwrap_or_default()
            .to_string_lossy();
        let ours = ["kicad_pcb", "kicad_pro", "kicad_dru", "gbr", "drl"].contains(&&*end)
            || ["README.txt", "CHANGES.txt", "export.json"].contains(&name.as_str());
        if ours && !known.contains(&name) && f.file_type().is_ok_and(|t| !t.is_dir()) {
            other.push(name);
        }
    }
    other.sort();
    Ok(json!({"files": names, "other_files": other}))
}
/// Writes every file or none: all are written under another name first, then renamed.
pub(crate) fn write_all(files: &[(PathBuf, Vec<u8>)], overwrite: bool) -> Res<()> {
    let there: Vec<String> = files
        .iter()
        .filter(|(f, _)| f.is_dir() || (!overwrite && f.symlink_metadata().is_ok()))
        .map(|(f, _)| f.display().to_string())
        .collect();
    if let Some(first) = there.first() {
        let more = match there.len() - 1 {
            0 => String::new(),
            n => format!(" and {n} more files"),
        };
        return Err(CommandError {
            field: Some("overwrite".into()),
            ..err(
                "exists",
                format!("{first}{more} already exist; pass overwrite: true to replace files"),
            )
        });
    }
    let mut ready: Vec<(PathBuf, &PathBuf)> = Vec::new();
    let mut write = || -> std::io::Result<()> {
        for (path, bytes) in files {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let name = format!(".{:032x}.tmp", ShapeId::new().0);
            let draft = path.with_file_name(name);
            ready.push((draft.clone(), path));
            let mut file = std::fs::File::create_new(&draft)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        for (draft, path) in &ready {
            std::fs::rename(draft, path)?;
        }
        Ok(())
    };
    write().map_err(|e| {
        for (draft, _) in &ready {
            let _ = std::fs::remove_file(draft);
        }
        failed(format!("The files could not be written: {e}"))
    })
}
fn stop(access: &Access) -> Res<()> {
    if access.cancel.is_cancelled() {
        return Err(err("cancelled", "Cancelled"));
    }
    Ok(())
}
/// A project name as a file name.
fn file_name(p: &Project) -> String {
    safe_name(cc_fab::title(p))
}
pub(crate) fn safe_name(name: &str) -> String {
    let safe = |c: char| {
        if c.is_alphanumeric() || "-_ ".contains(c) {
            c
        } else {
            '_'
        }
    };
    let name: String = name.chars().take(80).map(safe).collect();
    match name.trim() {
        "" => "board".into(),
        n if cc_fab::reserved(n) => format!("_{n}"),
        n => n.into(),
    }
}
/// What speaks against sending the board out.
pub(crate) struct State {
    errors: usize,
    /// The first of the errors.
    first: Option<String>,
    open: usize,
    differences: Vec<String>,
    empty: Vec<String>,
}
impl State {
    pub(crate) fn of(p: &Project, drc: &cc_drc::Drc, access: &Access) -> Res<Self> {
        let b = board(p)?;
        let mut errors = drc.check(&access.cancel);
        stop(access)?;
        errors.retain(|f| f.severity == Severity::Error);
        Ok(State {
            errors: errors.len(),
            first: errors.into_iter().next().map(|f| f.message),
            open: cc_net::ratsnest(b).len(),
            differences: differences(p),
            empty: empty_pours(b),
        })
    }
    fn clean(&self) -> bool {
        self.errors + self.open + self.differences.len() + self.empty.len() == 0
    }
    fn why(&self) -> String {
        let mut why = Vec::new();
        if let Some(first) = self.differences.first() {
            why.push(format!(
                "{} differences from the schematic (first: {first}); run board.update_from_schematic",
                self.differences.len()
            ));
        }
        if !self.empty.is_empty() {
            why.push(format!(
                "pours without any copper: {}; connect their net there or delete them",
                self.empty.join(", ")
            ));
        }
        if self.errors + self.open > 0 {
            let first = self.first.as_ref().map(|f| format!(" (first: {f})"));
            why.push(format!(
                "{} DRC errors{} and {} unrouted connections; run drc.run and fix them",
                self.errors,
                first.unwrap_or_default(),
                self.open
            ));
        }
        why.join(". ")
    }
    /// The one check before files leave for the manufacturer.
    pub(crate) fn ready(&self) -> Res<()> {
        if self.clean() {
            return Ok(());
        }
        Err(err(
            "not_ready",
            format!(
                "The board is not ready: {}. Or pass force: true to export anyway",
                self.why()
            ),
        ))
    }
    /// For files that are written all the same: the counts, and a sentence if one is not zero.
    pub(crate) fn tell(&self, out: &mut Value) {
        out["drc_errors"] = json!(self.errors);
        out["unrouted"] = json!(self.open);
        out["differences"] = json!(self.differences.len());
        out["empty_pours"] = json!(self.empty.len());
        if !self.clean() {
            out["note"] = json!(format!("The board is not ready: {}", self.why()));
        }
    }
}
/// What `board.update_from_schematic` would change. A board that was drawn without a schematic has nothing to compare.
pub(crate) fn differences(p: &Project) -> Vec<String> {
    let drawn = p.sheets.values().any(|s| !s.symbols.is_empty());
    let boards = p.board.iter().flat_map(|b| b.footprints.values());
    if !drawn && boards.clone().all(|f| f.symbol.is_none()) {
        return Vec::new();
    }
    cc_net::update_board(&mut p.clone())
}
/// Pours that were filled and got no copper, because nothing of their net is there.
fn empty_pours(b: &Board) -> Vec<String> {
    let name = |l: &LayerId| {
        let own = b.layers.iter().find(|x| x.id == *l);
        own.map_or(l.0.to_string(), |l| l.name.clone())
    };
    let pours = b.zones.values().filter(|z| !z.keepout);
    pours
        .filter(|z| z.fill.values().all(Vec::is_empty))
        .map(|z| {
            let layers: Vec<String> = z.layers.iter().map(name).collect();
            let net = z.net.as_ref().map_or("no net", |n| &n.0);
            format!("{net} on {}", layers.join(" and "))
        })
        .collect()
}
fn all(q: AllP, p: &Project, access: &Access) -> Res<Value> {
    board(p)?;
    let drc = cc_drc::Drc::new(p);
    // Refuses fills that are out of date, so nothing below runs on an old pour.
    cc_fab::gerbers(p).map_err(failed)?;
    let state = State::of(p, &drc, access)?;
    if !q.force {
        state.ready()?;
    }
    let there = |o: &Output| match o {
        Output::SchematicPdf => !p.sheets.is_empty(),
        Output::Panel => p.panel.is_some(),
        _ => true,
    };
    let what = Output::ALL.iter().map(|o| o.0).filter(there).collect();
    let (mut files, left_out) = make(p, &drc, &what, q.force, access)?;
    let text = readme(p, &drc, &files, &left_out, &state)?;
    files.push(("README.txt".into(), text.into_bytes()));
    stop(access)?;
    let dir = access.check(&q.path)?;
    let mut out = write_folder(access, &dir, files, FOLDERS, q.overwrite)?;
    out["left_out"] = json!(left_out);
    Ok(listed(p, out))
}
/// Where the outputs of a project lie below their folder.
pub(crate) const FOLDERS: &[&str] = &[
    "gerber",
    "assembly",
    "docs",
    "fab",
    "panel/gerber",
    "panel/fab",
    "panel/assembly",
    "panel/docs",
];
type Files = Vec<(String, Vec<u8>)>;
/// The files of these outputs, and sentences about what is not in them.
pub(crate) fn make(
    p: &Project,
    drc: &cc_drc::Drc,
    what: &BTreeSet<Output>,
    force: bool,
    access: &Access,
) -> Res<(Files, Vec<String>)> {
    let mut files: Files = Vec::new();
    // An unfinished board can be too broken for some of these, for example with an open edge; the rest is still useful.
    let mut left_out: Vec<String> = Vec::new();
    // The lists of two variants must not be mistaken for each other.
    let tag = cc_fab::variant(p).map_or(String::new(), |v| format!("-{}", safe_name(v)));
    let table = || cc_fab::bom(p, &[]).map_err(failed);
    for o in what {
        stop(access)?;
        let (name, made) = match o {
            Output::Gerber => {
                let all = cc_fab::gerbers(p).map_err(failed)?.into_iter();
                files.extend(all.map(|(n, b)| (format!("gerber/{n}"), b)));
                continue;
            }
            Output::BomCsv => (
                format!("assembly/bom{tag}.csv"),
                Ok(table()?.csv().into_bytes()),
            ),
            Output::BomHtml => (
                format!("assembly/bom{tag}.html"),
                Ok(table()?.html(p).into_bytes()),
            ),
            Output::PickPlace => (
                format!("assembly/pick-and-place{tag}.csv"),
                Ok(cc_fab::pick_place_csv(p).into_bytes()),
            ),
            Output::SchematicPdf => {
                let bytes = cc_fab::pdf(p, true, None).map_err(failed)?;
                ("docs/schematic.pdf".into(), Ok(bytes))
            }
            Output::BoardPdf => {
                let layers = cc_fab::board_layers(p);
                let bytes = cc_fab::pdf(p, false, Some(&layers)).map_err(failed)?;
                ("docs/board.pdf".into(), Ok(bytes))
            }
            Output::Ipc356 => (
                "fab/ipc-d-356a.ipc".into(),
                cc_fab::ipc356(p).map(String::into_bytes),
            ),
            Output::Ipc2581 => (
                "fab/ipc-2581.xml".into(),
                cc_fab::ipc2581(p).map(String::into_bytes),
            ),
            Output::Odb => ("fab/odb.tgz".into(), cc_fab::odb_tgz(p)),
            Output::KicadPcb => {
                for (kind, text) in kicad_files(p, drc, &file_name(p))? {
                    files.push((format!("{}.{kind}", file_name(p)), text.into_bytes()));
                }
                continue;
            }
            Output::Step => {
                // Nobody makes the board from this one, so it never holds back the rest.
                let name = "assembly/board.step";
                match step(p, board(p)?, access, true, false) {
                    Ok(made) => {
                        let line = |m: &cc_step::Missing| {
                            format!("{name}: {} is not in it, {}", m.designator, m.reason)
                        };
                        left_out.extend(made.missing.iter().map(line));
                        left_out.extend(made.notes.iter().map(|n| format!("{name}: {n}")));
                        files.push((name.into(), made.bytes));
                    }
                    Err(e) if e.code == "cancelled" => return Err(e),
                    Err(e) => left_out.push(format!("{name}: {}", e.message)),
                }
                continue;
            }
            Output::Panel => {
                match crate::panel::files(p, force, access) {
                    Ok((_, made, notes)) => {
                        left_out.extend(notes.iter().map(|n| format!("panel/{n}")));
                        let made = made.into_iter().map(|(n, b)| (format!("panel/{n}"), b));
                        files.extend(made);
                    }
                    Err(e) if force && e.code != "cancelled" => {
                        left_out.push(format!("panel: {}", e.message));
                    }
                    Err(e) => return Err(e),
                }
                continue;
            }
        };
        match made {
            Ok(bytes) => files.push((name, bytes)),
            Err(e) if force => left_out.push(format!("{name}: {e}")),
            Err(e) => return Err(failed(e)),
        }
    }
    Ok((files, left_out))
}
/// The board for KiCad, and beside it the rules its check needs, by extension.
fn kicad_files(p: &Project, drc: &cc_drc::Drc, stem: &str) -> Res<[(&'static str, String); 3]> {
    Ok([
        ("kicad_pcb", cc_kicad::write_pcb(p).map_err(failed)?),
        (
            "kicad_pro",
            kicad_project(p, drc, &format!("{stem}.kicad_pro")),
        ),
        ("kicad_dru", cc_kicad::write_rules(p, drc.board_limits())),
    ])
}
/// Did we write this file, and has neither KiCad nor anybody else changed it since?
fn made_here(kind: &str, text: &str) -> bool {
    if kind == "kicad_dru" {
        return cc_kicad::own_rules(text);
    }
    // KiCad adds its own sections as soon as it saves the project.
    let keys = |v: &Value| -> Vec<String> {
        let all = v.as_object().into_iter().flatten();
        all.map(|(k, _)| k.clone()).collect()
    };
    serde_json::from_str::<Value>(text).is_ok_and(|v| {
        keys(&v) == ["board", "meta", "net_settings"] && keys(&v["board"]) == ["design_settings"]
    })
}
pub(crate) fn kicad(q: PickP, p: &Project, access: &Access) -> Res<Value> {
    cc_fab::check_fills(board(p)?).map_err(failed)?;
    let path = access.check(&q.path)?;
    if ["kicad_pro", "kicad_dru"]
        .iter()
        .any(|k| path.with_extension(k) == path)
    {
        return Err(bad(
            "path",
            "The board is a .kicad_pcb file; the others are written beside it",
        ));
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let [(_, pcb), beside @ ..] = kicad_files(p, &cc_drc::Drc::new(p), &stem)?;
    let (mut files, mut kept) = (Vec::new(), Vec::new());
    for (kind, text) in beside {
        let file = access.check(&path.with_extension(kind))?;
        let free = file.symlink_metadata().is_err();
        let ours = || std::fs::read_to_string(&file).is_ok_and(|t| made_here(kind, &t));
        if free || q.overwrite || ours() {
            files.push((file, text.into_bytes()));
        } else {
            kept.push(file);
        }
    }
    write_all(&[(path.clone(), pcb.into_bytes())], q.overwrite)?;
    write_all(&files, true)?;
    let mut written = vec![path];
    written.extend(files.into_iter().map(|f| f.0));
    let mut out = json!({"files": written});
    if !kept.is_empty() {
        out["kept"] = json!(kept);
        out["note"] = json!(
            "The files in kept were not made here, or were changed since, so KiCad checks with the rules in them; pass overwrite: true to replace them"
        );
    }
    let areas = cc_kicad::judged_whole(p, cc_drc::Drc::new(p).board_limits());
    if !areas.is_empty() {
        let text = format!(
            "KiCad can report more clearance errors than the check here: tracks run partly through {}, and it judges the whole track by the clearance of the area",
            areas.join(", ")
        );
        let first = out["note"].as_str().map(|n| format!("{n}. "));
        out["note"] = json!(first.unwrap_or_default() + &text);
    }
    Ok(out)
}
/// Our design rules for KiCad: without them its check uses its own limits and reports copper that keeps ours.
fn kicad_project(p: &Project, drc: &cc_drc::Drc, file: &str) -> String {
    let own = drc.board_limits();
    let firm: Vec<Limits> = p.classes.values().map(NetClass::firm).collect();
    let all: Vec<&Limits> = (p.rules.values().map(|r| &r.limits))
        .chain(&firm)
        .chain([own])
        .collect();
    let least = |f: &dyn Fn(&Limits) -> Option<Nm>| all.iter().filter_map(|l| f(l)).min();
    let mm = |v: Option<Nm>| v.unwrap_or_default().to_mm();
    let gap = mm(least(&|l| l.clearance));
    let rules = json!({
        "min_clearance": gap,
        "min_copper_edge_clearance": gap,
        "min_hole_clearance": gap,
        "min_hole_to_hole": cc_drc::HOLE_GAP.to_mm(),
        "min_through_hole_diameter": mm(least(&|l| l.via.map(|v| v.1))),
        "min_track_width": mm(least(&|l| l.width.map(|w| w.0))),
        "min_via_annular_width": mm(least(&|l| l.annular)),
        "min_via_diameter": mm(least(&|l| l.via.map(|v| v.0))),
    });
    // What a class leaves open comes from the rules for the whole board.
    let class = |name: &str, l: &Limits, priority: usize| {
        let width = l.width.or(own.width).map(|w| w.1.max(w.0).min(w.2));
        let via = l.via.or(own.via).unwrap_or_default();
        json!({
            "name": name,
            "priority": priority,
            "clearance": mm(l.clearance.or(own.clearance)),
            "track_width": mm(width),
            "via_diameter": via.0.to_mm(),
            "via_drill": via.1.to_mm(),
            "diff_pair_gap": mm(l.pair_gap.or(own.pair_gap)),
            "diff_pair_width": mm(width),
        })
    };
    let mut classes = vec![class("Default", own, i32::MAX as usize)];
    let mut patterns = Vec::new();
    for (k, c) in p.classes.values().enumerate() {
        classes.push(class(&c.name, &c.limits, k));
        let nets = c.nets.iter();
        patterns.extend(nets.map(|n| json!({"netclass": c.name, "pattern": n.0})));
    }
    let v = json!({
        "board": {"design_settings": {"rules": rules}},
        "meta": {"filename": file, "version": 1},
        "net_settings": {"classes": classes, "meta": {"version": 4}, "netclass_patterns": patterns},
    });
    format!("{v:#}")
}
pub(crate) fn about(name: &str) -> String {
    let layer = |rest: &str| rest.trim_end_matches(".gbr").replace('-', " ");
    if let Some(inner) = name.strip_prefix("panel/") {
        return match inner {
            "gerber/v-score.gbr" => "Panel: lines to score, on both sides".into(),
            "docs/panel.pdf" => "Panel: drawing with dimensions".into(),
            "fab/ipc-2581-panel.xml" => {
                "Panel: complete, the board once and its copies, IPC-2581 revision C".into()
            }
            "fab/odb-panel.tgz" => {
                "Panel: complete, the board once and its copies, ODB++ 8.1".into()
            }
            "assembly/panel.step" => "Panel: with its parts in 3D, STEP AP214, mm".into(),
            _ => format!("Panel: {}", about(inner)),
        };
    }
    match name {
        n if n.starts_with("assembly/bom") && n.ends_with(".csv") => "Bill of materials for spreadsheets".into(),
        n if n.starts_with("assembly/bom") => "Bill of materials for reading and printing".into(),
        n if n.starts_with("assembly/pick-and-place") => {
            "Part positions, mm, same origin as the Gerber files; angles counterclockwise, seen from the top. A bottom part at 0 lies as if flipped over its top edge, as in KiCad's list".into()
        }
        "assembly/board.step" => "Board with its parts in 3D, STEP AP214, mm".into(),
        "fab/ipc-d-356a.ipc" => {
            "Netlist for the electrical test of the bare board, IPC-D-356A, mm".into()
        }
        "fab/ipc-2581.xml" => {
            "Complete board with stackup, parts and nets, IPC-2581 revision C".into()
        }
        "fab/odb.tgz" => "Complete board with stackup, parts and nets, ODB++ 8.1".into(),
        "docs/schematic.pdf" => "Schematic and parts list".into(),
        "docs/board.pdf" => {
            "Assembly drawings, board layers, drill drawing and fabrication notes".into()
        }
        "CHANGES.txt" => "What changed since the last export of this job".into(),
        "gerber/edge.gbr" => "Board edge".into(),
        "gerber/drill-npth.drl" => "Holes without plating".into(),
        "gerber/drill-pth.drl" => "Plated holes through the whole board".into(),
        n if n.ends_with(".kicad_pcb") => "Board for KiCad 8 or later; KiCad 10 if vias are open, filled or plugged".into(),
        n if n.ends_with(".kicad_dru") => "Rules for areas and single nets for KiCad".into(),
        n if n.ends_with(".kicad_pro") => "KiCad project with the design rules and net classes".into(),
        n => match n.strip_prefix("gerber/") {
            Some(l) if l.starts_with("copper-L") => {
                format!("Copper layer {}, counted from the top", layer(&l[8..]))
            }
            Some(l) if l.starts_with("drill-pth-") => {
                let ends = l[10..].trim_end_matches(".drl").replace("-L", " to L");
                format!("Plated holes from {ends}")
            }
            Some(l) if l.starts_with("silk") => layer(l).replace("silk", "Silkscreen,"),
            Some(l) if l.starts_with("mask") => layer(l).replace("mask", "Solder mask openings,"),
            Some(l) if l.starts_with("paste") => layer(l).replace("paste", "Solder paste,"),
            Some(l) => format!("Additional drawing, {}", layer(l)),
            None => String::new(),
        },
    }
}
pub(crate) fn readme(
    p: &Project,
    drc: &cc_drc::Drc,
    files: &[(String, Vec<u8>)],
    left_out: &[String],
    state: &State,
) -> Res<String> {
    let f = cc_fab::facts(p).map_err(failed)?;
    let mm = |v: Option<Nm>| v.map_or("none".into(), |v| format!("{} mm", v.to_mm()));
    // The smallest gap any rule allows; the check above makes sure that every real gap is at least that.
    let rules = p.rules.values().map(|r| &r.limits);
    let rules = rules.chain(p.classes.values().map(|c| &c.limits));
    let gap = rules
        .filter_map(|l| l.clearance)
        .chain(drc.limits_for(None, F_CU, Pt::default()).clearance)
        .min();
    let checked = if state.clean() {
        "no errors, everything routed".into()
    } else {
        let mut text = format!(
            "NOT CLEAN: {} errors, {} unrouted connections",
            state.errors, state.open
        );
        if !state.differences.is_empty() {
            text += ", differs from the schematic";
        }
        if !state.empty.is_empty() {
            text += ", pours without copper";
        }
        text + "; exported anyway"
    };
    let incomplete = unknown_parts(p);
    let mut rows = vec![
        ("Copper layers", f.copper_layers.to_string()),
        (
            "Board size",
            format!("{} x {} mm", f.size.x.to_mm(), f.size.y.to_mm()),
        ),
        ("Board thickness", mm(thickness(p))),
        ("Minimum track", mm(f.track)),
        ("Minimum gap", format!("{} (design rule)", mm(gap))),
        ("Minimum drill", mm(f.drill)),
        ("Design rule check", checked),
    ];
    rows.extend(cc_fab::fabrication(p));
    for key in ["revision", "date"] {
        if let Some(v) = p.info.get(key).filter(|v| !v.trim().is_empty()) {
            let title = if key == "date" { "Date" } else { "Revision" };
            rows.insert(0, (title, v.trim().replace(char::is_control, " ")));
        }
    }
    if let Some(v) = cc_fab::variant(p) {
        rows.insert(0, ("Variant", v.replace(char::is_control, " ")));
    }
    let name = cc_fab::title(p).replace(char::is_control, " ");
    let mut out = format!("{name}\r\nMade with CircuitCraft\r\n\r\n");
    for (k, v) in rows {
        out += &format!("{:<20}{v}\r\n", format!("{k}:"));
    }
    out += "\r\nStackup, from the top\r\n";
    for l in p
        .board
        .iter()
        .flat_map(|b| &b.layers)
        .filter(|l| in_stack(l))
    {
        let name = l.name.replace(char::is_control, " ");
        let kind = match (l.kind, l.epsilon_r) {
            (LayerKind::Copper, _) => "copper".into(),
            (LayerKind::Mask, _) => "solder mask".into(),
            (_, Some(e)) => format!("dielectric, relative permittivity {e}"),
            _ => "dielectric".into(),
        };
        let thick = format!("{} mm", l.thickness.to_mm());
        out += &format!("  {name:<18}{thick:<10}{kind}\r\n");
    }
    if files.iter().any(|f| f.0.starts_with("gerber/")) {
        out += "\r\nThe files in gerber/ are enough to make the board. fab/ipc-2581.xml and fab/odb.tgz each hold the same board in\r\none file; use one of the three.\r\n";
    }
    out += "\r\nFiles\r\n";
    let wide = files.iter().map(|f| f.0.chars().count()).max().unwrap_or(0);
    for (name, _) in files {
        out += &format!("  {name:<wide$}  {}\r\n", about(name));
    }
    for (title, lines) in [
        ("Differences from the schematic", &state.differences[..]),
        ("Pours without copper", &state.empty),
        ("Left out", left_out),
        ("Parts lists", incomplete.as_slice()),
    ] {
        if lines.is_empty() {
            continue;
        }
        out += &format!("\r\n{title}\r\n");
        for l in lines {
            out += &format!("  {}\r\n", l.replace(char::is_control, " "));
        }
    }
    Ok(out)
}
fn in_stack(l: &Layer) -> bool {
    matches!(
        l.kind,
        LayerKind::Copper | LayerKind::Dielectric | LayerKind::Mask
    )
}
/// Copper, dielectric and mask; `None` when the stack is not described.
fn thickness(p: &Project) -> Option<Nm> {
    let layers = p.board.iter().flat_map(|b| &b.layers);
    let layers = layers.filter(|l| in_stack(l));
    let all = layers.fold(Nm(0), |n, l| n + l.thickness);
    Some(all).filter(|n| n.0 > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(tag: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("cc-outputs-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn routed() -> Session {
        let mut s = Session::new(samples::divider());
        s.execute("route.auto", &json!({})).unwrap();
        s.execute("pour.create", &json!({"net": "0", "layer": 31}))
            .unwrap();
        s
    }
    #[test]
    fn everything_or_nothing() {
        let d = dir("all");
        let out = d.0.join("out");
        let mut s = routed();
        let go = |s: &mut Session, extra: Value| {
            let mut v = json!({"path": out});
            v.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            s.execute("export.all", &v)
        };
        // The pour was never filled.
        let e = go(&mut s, json!({"force": true})).unwrap_err();
        assert!(e.message.contains("pour.fill"), "{e:?}");
        s.execute("pour.fill", &json!({})).unwrap();
        // One file in the way stops all the others.
        std::fs::create_dir_all(out.join("docs")).unwrap();
        std::fs::write(out.join("docs/board.pdf"), "mine").unwrap();
        assert_eq!(go(&mut s, json!({})).unwrap_err().code, "exists");
        assert_eq!(std::fs::read(out.join("docs/board.pdf")).unwrap(), b"mine");
        assert!(!out.join("gerber").exists() && !out.join("README.txt").exists());
        std::fs::write(out.join("docs/old.pdf"), "old").unwrap();

        let r = go(&mut s, json!({"overwrite": true})).unwrap();
        assert_eq!(r["other_files"], json!(["docs/old.pdf"]));
        let readme = std::fs::read_to_string(out.join("README.txt")).unwrap();
        let mut wanted: Vec<String> = Vec::new();
        for f in r["files"].as_array().unwrap() {
            let f = f.as_str().unwrap();
            assert!(out.join(f).metadata().unwrap().len() > 0, "{f}");
            assert!(f == "README.txt" || readme.contains(f), "{f}");
            wanted.push(f.into());
        }
        for f in [
            "gerber/copper-L2.gbr",
            "assembly/bom.html",
            "docs/schematic.pdf",
            "divider.kicad_pcb",
            "divider.kicad_dru",
            "fab/ipc-d-356a.ipc",
            "fab/ipc-2581.xml",
            "fab/odb.tgz",
            "assembly/board.step",
        ] {
            assert!(wanted.iter().any(|w| w == f), "{f}");
        }
        for text in [
            "Copper layers:      2\r\n",
            "40 x 30 mm",
            "no errors",
            "Copper layer 1,",
            "Board thickness:    1.6 mm",
            "  FR4               1.51 mm   dielectric, relative permittivity 4.5\r\n",
        ] {
            assert!(readme.contains(text), "{text}\n{readme}");
        }
        // A panel comes along in a folder of its own.
        s.execute("panel.set", &json!({"rows": 2, "columns": 2}))
            .unwrap();
        let r = go(&mut s, json!({"overwrite": true})).unwrap();
        let names = r["files"].to_string();
        for f in [
            "panel/gerber/copper-L1.gbr",
            "panel/gerber/v-score.gbr",
            "panel/docs/panel.pdf",
        ] {
            assert!(names.contains(f) && out.join(f).exists(), "{f}: {names}");
        }
        let readme = std::fs::read_to_string(out.join("README.txt")).unwrap();
        assert!(readme.contains("Panel: Copper layer 1"), "{readme}");
        s.execute("panel.remove", &json!({})).unwrap();
        // The title names the files; an open edge leaves out what cannot be written, and says so.
        let mut p = (**s.project()).clone();
        p.info.insert("title".into(), "Front/end".into());
        p.board.as_mut().unwrap().outline.pop();
        let mut open = Session::new(p);
        let e = go(&mut open, json!({"overwrite": true}));
        assert!(e.is_err(), "{e:?}");
        let r = go(&mut open, json!({"overwrite": true, "force": true})).unwrap();
        let left = r["left_out"].as_array().unwrap();
        assert!(left.len() == 3 && left[0].as_str().unwrap().contains("not closed"));
        assert!(out.join("Front_end.kicad_pcb").exists());
        let readme = std::fs::read_to_string(out.join("README.txt")).unwrap();
        assert!(
            readme.starts_with("Front/end\r\n")
                && readme.contains("Left out\r\n  fab/ipc-2581.xml: ")
        );
        // No drafts are left behind.
        let left = std::fs::read_dir(out.join("gerber")).unwrap();
        assert!(
            left.flatten()
                .all(|f| !f.file_name().to_string_lossy().starts_with('.'))
        );
    }
    #[test]
    fn an_unfinished_board_needs_force() {
        let d = dir("force");
        let mut s = Session::new(samples::divider());
        let out = d.0.join("out");
        let e = s.execute("export.all", &json!({"path": out})).unwrap_err();
        assert_eq!(e.code, "not_ready");
        assert!(e.message.contains("unrouted") && !out.exists(), "{e:?}");
        s.execute("export.all", &json!({"path": out, "force": true}))
            .unwrap();
        let readme = std::fs::read_to_string(out.join("README.txt")).unwrap();
        assert!(readme.contains("NOT CLEAN"), "{readme}");
    }
    #[test]
    fn a_board_that_left_its_schematic_needs_force() {
        let d = dir("stale");
        let out = d.0.join("out");
        let mut good = routed();
        good.execute("pour.fill", &json!({})).unwrap();
        let p = (**good.project()).clone();
        // Refused with the word in it; forced, the README has the line. Returns the README.
        let check = |p: Project, word: &str, line: &str| {
            let _ = std::fs::remove_dir_all(&out);
            let mut s = Session::new(p);
            let e = s.execute("export.all", &json!({"path": out})).unwrap_err();
            assert!(e.code == "not_ready" && e.message.contains(word), "{e:?}");
            assert!(!out.exists());
            s.execute("export.all", &json!({"path": out, "force": true}))
                .unwrap();
            let readme = std::fs::read_to_string(out.join("README.txt")).unwrap();
            assert!(readme.contains(line), "{readme}");
            assert!(readme.contains("NOT CLEAN") && !readme.contains("no errors"));
        };
        let update = "board.update_from_schematic";
        let mut cut = p.clone();
        for s in cut.sheets.values_mut() {
            s.wires.clear();
        }
        check(cut, update, "\r\nDifferences from the schematic\r\n  ");
        let mut gone = p.clone();
        for s in gone.sheets.values_mut() {
            s.symbols.retain(|_, y| y.designator != "R2");
        }
        check(gone, update, "  R2 removed\r\n");
        // The whole schematic is gone, but the parts still come from one.
        let mut empty = p.clone();
        empty.sheets.values_mut().for_each(|s| s.symbols.clear());
        check(empty, update, "  R1 removed\r\n");
        // A net without copper gets no polygon.
        let mut pour = p.clone();
        let b = pour.board.as_mut().unwrap();
        let mut zone = b.zones.values().next().unwrap().clone();
        zone.net = Some(NetName("ghost".into()));
        zone.fill.values_mut().for_each(Vec::clear);
        b.zones.insert(ZoneId(1), zone);
        check(
            pour,
            "ghost on B.Cu",
            "\r\nPours without copper\r\n  ghost on B.Cu\r\n",
        );
        // Drawn without a schematic there is nothing to compare.
        let mut alone = p;
        alone.sheets.clear();
        let b = alone.board.as_mut().unwrap();
        b.footprints.values_mut().for_each(|f| f.symbol = None);
        let _ = std::fs::remove_dir_all(&out);
        Session::new(alone)
            .execute("export.all", &json!({"path": out}))
            .unwrap();
        let readme = std::fs::read_to_string(out.join("README.txt")).unwrap();
        assert!(readme.contains("no errors, everything routed"), "{readme}");
    }
    #[cfg(unix)]
    #[test]
    fn a_linked_folder_does_not_lead_out() {
        let d = dir("link");
        let (inside, outside) = (d.0.join("in"), d.0.join("out"));
        for f in [&inside, &outside] {
            std::fs::create_dir_all(f).unwrap();
        }
        std::os::unix::fs::symlink(&outside, inside.join("gerber")).unwrap();
        let access = Access {
            roots: Some(vec![inside.clone()]),
            ..Default::default()
        };
        let v = json!({"path": inside, "force": true, "overwrite": true});
        let mut s = Session::new(samples::divider());
        let e = s.execute_with("export.all", &v, &access).unwrap_err();
        assert_eq!(e.code, "outside_allowed");
        assert!(!inside.join("README.txt").exists());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        for id in [
            "export.pdf",
            "export.bom",
            "export.pick_place",
            "export.ipc356",
            "export.ipc2581",
            "export.odb",
            "export.step",
        ] {
            let mut v = json!({"path": outside.join("x")});
            if id == "export.pdf" {
                v["what"] = json!("both");
            }
            let e = s.execute_with(id, &v, &access).unwrap_err();
            assert_eq!(e.code, "outside_allowed", "{id}");
        }
    }
    #[test]
    fn single_files() {
        let d = dir("one");
        let mut s = routed();
        let run = |s: &mut Session, id: &str, v: Value| s.execute(id, &v).map_err(|e| e.code);
        let bom = d.0.join("bom.html");
        assert!(run(&mut s, "export.bom", json!({})).unwrap()["csv"].is_string());
        run(&mut s, "export.bom", json!({"path": bom})).unwrap();
        assert!(
            std::fs::read_to_string(&bom)
                .unwrap()
                .starts_with("<!DOCTYPE")
        );
        let again = run(&mut s, "export.bom", json!({"path": bom}));
        assert_eq!(again, Err("exists".into()));
        for wrong in [
            json!({"group": ["colour"]}),
            json!({"format": "html"}),
            json!({"format": "xls"}),
        ] {
            let r = run(&mut s, "export.bom", wrong.clone());
            assert_eq!(r, Err("invalid_params".into()), "{wrong}");
        }
        for id in ["export.ipc2581", "export.odb"] {
            let r = run(&mut s, id, json!({"path": d.0.join("early")}));
            assert_eq!(r, Err("failed".into()), "{id}: the pour is not filled");
        }
        let path = d.0.join("a.pdf");
        let r = run(&mut s, "export.pdf", json!({"path": path, "what": "both"}));
        assert_eq!(r, Err("failed".into()), "the pour is not filled");
        run(&mut s, "pour.fill", json!({})).unwrap();
        run(&mut s, "export.pdf", json!({"path": path, "what": "both"})).unwrap();
        assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF-1.7"));
        let r = run(
            &mut s,
            "export.pdf",
            json!({"path": path, "what": "board", "layers": [77], "overwrite": true}),
        );
        assert_eq!(r, Err("failed".into()));
        run(
            &mut s,
            "export.pick_place",
            json!({"path": d.0.join("p.csv")}),
        )
        .unwrap();
        for (id, name, start) in [
            ("export.ipc356", "b.ipc", &b"P  JOB   divider"[..]),
            ("export.ipc2581", "b.xml", b"<?xml"),
            ("export.odb", "b.TGZ", &[0x1f, 0x8b]),
            ("export.step", "b.step", b"ISO-10303-21;"),
        ] {
            let v = json!({"path": d.0.join(name)});
            run(&mut s, id, v.clone()).unwrap();
            assert!(std::fs::read(d.0.join(name)).unwrap().starts_with(start));
            assert_eq!(run(&mut s, id, v), Err("exists".into()), "{id}");
        }
        let job = d.0.join("job");
        let old = job.join("steps/pcb/layers/old/features");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "").unwrap();
        let r = run(&mut s, "export.odb", json!({"path": job})).unwrap();
        assert_eq!(r["other_files"], json!(["steps/pcb/layers/old/features"]));
        assert!(job.join("matrix/matrix").exists());
        let depth = s.undo_depth();
        run(&mut s, "export.bom", json!({})).unwrap();
        assert_eq!(s.undo_depth(), depth);
    }
    #[test]
    fn kicad_gets_the_rules_and_the_net_classes() {
        let d = dir("kicad-rules");
        let mut s = routed();
        let net = s.project().board.iter().flat_map(|b| b.tracks.values());
        let net = net.filter_map(|t| t.net.clone()).next().unwrap().0;
        s.execute(
            "class.set",
            &json!({"name": "Fine", "nets": [net], "limits": {"clearance": 150000}}),
        )
        .unwrap();
        s.execute("pour.fill", &json!({})).unwrap();
        let r = s
            .execute("export.all", &json!({"path": d.0, "overwrite": true}))
            .unwrap();
        let files = r["files"].as_array().unwrap().iter();
        let name = files
            .filter_map(Value::as_str)
            .find(|f| f.ends_with(".kicad_pro"));
        let text = std::fs::read_to_string(d.0.join(name.unwrap())).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        let rules = &v["board"]["design_settings"]["rules"];
        assert_eq!(rules["min_hole_clearance"], json!(0.15));
        assert_eq!(rules["min_copper_edge_clearance"], json!(0.15));
        let classes = v["net_settings"]["classes"].as_array().unwrap();
        let of = |n: &str| classes.iter().find(|c| c["name"] == n).unwrap();
        assert_eq!(of("Default")["clearance"], json!(0.2));
        assert_eq!(of("Fine")["clearance"], json!(0.15));
        assert_eq!(of("Fine")["track_width"], of("Default")["track_width"]);
        let want = json!([{"netclass": "Fine", "pattern": net}]);
        assert_eq!(v["net_settings"]["netclass_patterns"], want);
    }
    #[test]
    fn the_board_for_kicad_brings_its_rules() {
        let d = dir("kicad-one");
        let mut s = routed();
        s.execute("pour.fill", &json!({})).unwrap();
        let path = d.0.join("b.kicad_pcb");
        let beside = |k: &str| path.with_extension(k);
        let v = json!({"path": path});
        let r = s.execute("export.kicad_pcb", &v).unwrap();
        assert_eq!(r["files"].as_array().unwrap().len(), 3);
        assert!(r.get("kept").is_none() && r.get("note").is_none());
        // An area that every track runs through, with less and with more clearance than the board.
        let ring = [(-5.0, 10.0), (60.0, 10.0), (60.0, 16.0), (-5.0, 16.0)];
        let ring = ring.map(|(x, y)| Pt::mm(x, y));
        for (clearance, told) in [(100_000, false), (900_000, true)] {
            let q =
                json!({"name": "HV", "scope": {"Area": ring}, "limits": {"clearance": clearance}});
            s.execute("rule.set", &q).unwrap();
            let q = json!({"path": path, "overwrite": true});
            // The rule has made the pours old: they are not left out without a word.
            let was = std::fs::read(&path).unwrap();
            let e = s.execute("export.kicad_pcb", &q).unwrap_err();
            assert!(e.message.contains("run pour.fill first"), "{e:?}");
            assert_eq!(std::fs::read(&path).unwrap(), was);
            s.execute("pour.fill", &json!({})).unwrap();
            let r = s.execute("export.kicad_pcb", &q).unwrap();
            let note = r["note"].as_str().unwrap_or_default();
            assert_eq!(note.contains("partly through HV"), told, "{r}");
            s.execute("edit.undo", &json!({})).unwrap();
            s.execute("edit.undo", &json!({})).unwrap();
        }
        // Our own files are replaced, the board only if asked.
        assert_eq!(
            s.execute("export.kicad_pcb", &v).unwrap_err().code,
            "exists"
        );
        std::fs::remove_file(&path).unwrap();
        let r = s.execute("export.kicad_pcb", &v).unwrap();
        assert!(r.get("kept").is_none());
        // Changed by KiCad and by hand.
        let pro = std::fs::read_to_string(beside("kicad_pro")).unwrap();
        let mut theirs: Value = serde_json::from_str(&pro).unwrap();
        theirs["erc"] = json!({});
        std::fs::write(beside("kicad_pro"), theirs.to_string()).unwrap();
        let dru = std::fs::read_to_string(beside("kicad_dru")).unwrap();
        std::fs::write(beside("kicad_dru"), format!("{dru}# mine\n")).unwrap();
        std::fs::remove_file(&path).unwrap();
        let r = s.execute("export.kicad_pcb", &v).unwrap();
        assert_eq!(r["kept"], json!([beside("kicad_pro"), beside("kicad_dru")]));
        let kept = std::fs::read_to_string(beside("kicad_dru")).unwrap();
        assert!(kept.ends_with("# mine\n"));
        let v = json!({"path": path, "overwrite": true});
        let r = s.execute("export.kicad_pcb", &v).unwrap();
        assert!(r.get("kept").is_none());
        assert_eq!(std::fs::read_to_string(beside("kicad_dru")).unwrap(), dru);
        for wrong in ["kicad_pro", "kicad_dru"] {
            let v = json!({"path": beside(wrong), "overwrite": true});
            let e = s.execute("export.kicad_pcb", &v).unwrap_err();
            assert_eq!(e.code, "invalid_params");
        }
        // The mask limit is one for the whole board.
        for (scope, good) in [(json!("All"), true), (json!({"Net": "0"}), false)] {
            let v = json!({"name": "Mask", "scope": scope, "limits": {"mask": 80000}});
            assert_eq!(s.execute("rule.set", &v).is_ok(), good);
        }
    }
    /// A looser area gives no false errors in KiCad, a stricter one is enforced there; both survive the way back.
    #[test]
    fn kicad_checks_the_areas() {
        let program = "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli";
        let d = dir("kicad-areas");
        for (board, area) in [(200_000, 5_000_000), (5_000_000, 200_000)] {
            let mut s = routed();
            let ring = [(-5.0, -5.0), (200.0, -5.0), (200.0, 200.0), (-5.0, 200.0)];
            let ring = ring.map(|(x, y)| Pt::mm(x, y));
            for (name, scope, gap) in [
                ("Board", json!("All"), board),
                ("Dense", json!({"Area": ring}), area),
            ] {
                let v = json!({"name": name, "scope": scope, "limits": {"clearance": gap}});
                s.execute("rule.set", &v).unwrap();
            }
            s.execute("pour.fill", &json!({})).unwrap();
            let gaps = |s: &mut Session| {
                let r = s.execute("drc.run", &json!({})).unwrap();
                let all = r["findings"].as_array().unwrap().iter();
                all.filter(|f| f["code"] == "clearance").count()
            };
            let ours = gaps(&mut s);
            assert_eq!(ours > 0, area > board);
            let path = d.0.join("b.kicad_pcb");
            let v = json!({"path": path, "overwrite": true});
            s.execute("export.kicad_pcb", &v).unwrap();
            let mut back = Session::new(Project::default());
            back.execute("project.import_kicad", &json!({"path": path}))
                .unwrap();
            assert_eq!(gaps(&mut back), ours);
            if !Path::new(program).exists() {
                println!("SKIPPED: kicad-cli is missing");
                continue;
            }
            let report = d.0.join("r.json");
            let done = std::process::Command::new(program)
                .args(["pcb", "drc", "--format", "json", "-o"])
                .args([&report, &path])
                .output()
                .unwrap();
            assert!(done.status.success(), "{done:?}");
            let r: Value = serde_json::from_slice(&std::fs::read(report).unwrap()).unwrap();
            let all = r["violations"].as_array().unwrap().iter();
            let theirs = all.filter(|v| v["type"] == "clearance").count();
            assert_eq!(theirs > 0, area > board, "{r}");
        }
    }
    #[test]
    fn outputs_name_their_variant() {
        let d = dir("variant");
        let mut s = routed();
        s.execute("pour.fill", &json!({})).unwrap();
        let base = d.0.join("base");
        let r = s.execute("export.all", &json!({"path": base})).unwrap();
        let files = r["files"].to_string();
        assert!(
            files.contains("assembly/bom.csv") && files.contains("assembly/pick-and-place.csv")
        );
        for f in ["README.txt", "assembly/bom.html"] {
            let text = std::fs::read_to_string(base.join(f)).unwrap();
            assert!(!text.contains("Variant"), "{text}");
        }
        let id = s
            .execute("variant.set", &json!({"name": "Lite/2"}))
            .unwrap()["id"]
            .clone();
        let p = s.project().clone();
        let r1 = p.symbols().find(|x| x.1.designator == "R1").unwrap().0;
        // With and without a change of its own.
        for to in ["empty", "changed"] {
            s.execute("variant.activate", &json!({"id": id})).unwrap();
            let r = s
                .execute("export.all", &json!({"path": d.0.join(to)}))
                .unwrap();
            let files = r["files"].to_string();
            for f in [
                "bom-Lite_2.csv",
                "bom-Lite_2.html",
                "pick-and-place-Lite_2.csv",
            ] {
                assert!(files.contains(&format!("assembly/{f}")), "{files}");
            }
            let text = |f: &str| std::fs::read_to_string(d.0.join(to).join(f)).unwrap();
            let readme = text("README.txt");
            assert!(
                readme.contains("Variant:            Lite/2\r\n"),
                "{readme}"
            );
            let mut lines = readme.lines().filter(|l| l.contains("bom-Lite_2.csv"));
            assert!(lines.next().unwrap().contains("spreadsheets"), "{readme}");
            assert!(text("assembly/bom-Lite_2.html").contains("<dt>Variant</dt><dd>Lite/2</dd>"));
            let absent = json!({"id": id, "symbols": [r1], "fitted": false});
            s.execute("variant.assign", &absent).unwrap();
        }
    }
    #[test]
    fn old_files_of_ours_are_named() {
        let d = dir("old-files");
        let mut s = routed();
        s.execute("pour.fill", &json!({})).unwrap();
        for name in [
            "copper-L3.gbr",
            "drill-pth-L1-L2.drl",
            "mine.txt",
            "photo.png",
        ] {
            std::fs::write(d.0.join(name), "old").unwrap();
        }
        let r = s.execute("export.gerber", &json!({"path": d.0})).unwrap();
        assert_eq!(
            r["other_files"],
            json!(["copper-L3.gbr", "drill-pth-L1-L2.drl"])
        );
        assert!(r["files"].to_string().contains("copper-L1.gbr"));
        // The board under its old title, and what a job has left.
        let out = d.0.join("all");
        s.execute("export.all", &json!({"path": out})).unwrap();
        std::fs::write(out.join("CHANGES.txt"), "old").unwrap();
        std::fs::write(out.join("export.json"), "old").unwrap();
        let title = json!({"fields": {"title": "Aux"}});
        s.execute("project.set_info", &title).unwrap();
        let q = json!({"path": out, "overwrite": true});
        let r = s.execute("export.all", &q).unwrap();
        // Windows cannot store a file with the name of a device.
        assert!(out.join("_Aux.kicad_pcb").exists());
        assert_eq!(
            r["other_files"],
            json!([
                "CHANGES.txt",
                "divider.kicad_dru",
                "divider.kicad_pcb",
                "divider.kicad_pro",
                "export.json"
            ])
        );
    }
    #[test]
    fn names_that_windows_reserves_are_changed() {
        for (name, want) in [
            ("con", "_con"),
            (" LPT1 ", "_LPT1"),
            ("COM10", "COM10"),
            ("nul.x", "nul_x"),
        ] {
            assert_eq!(safe_name(name), want);
        }
    }
}
