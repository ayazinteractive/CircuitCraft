//! Writing files for manufacturing: the window for everything at once, and the single exports.
use super::{action, local, stale};
use crate::state::AppState;
use cc_model::*;
use cc_ui::{dock, forms, shell, shell::Tone};
use serde_json::json;
use std::path::PathBuf;
use std::time::{Duration, Instant};
mod jobs;
mod notes;

/// The output window.
#[derive(Default)]
pub struct Form {
    /// Empty: the project's own folder.
    folder: String,
    /// Why nothing was written, and the button that goes on anyway.
    problem: Option<(String, Option<(Go, &'static str)>)>,
    done: Option<String>,
    tab: usize,
    jobs: jobs::Form,
    /// Why a note for the maker was refused.
    refused: Option<String>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Go {
    /// The command and the file it writes in the folder; none for everything.
    one: Option<(&'static str, &'static str)>,
    overwrite: bool,
    force: bool,
}

pub fn safe_name(name: &str) -> String {
    let n: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    if n.trim().is_empty() {
        "board".into()
    } else {
        let n = n.trim();
        let mark = if cc_fab::reserved(n) { "_" } else { "" };
        format!("{mark}{n}")
    }
}
fn folder(s: &AppState) -> Result<PathBuf, String> {
    let home = crate::prefs::home().ok_or("HOME is not set. Set it and restart the app.")?;
    let name = safe_name(&s.session.project().name);
    Ok(home.join("Documents/CircuitCraft").join(name).join("fab"))
}
/// The folder that was typed; empty is the project's own, with this name.
pub fn chosen(s: &AppState, typed: &str, own: &str) -> Result<PathBuf, String> {
    let path = match typed.trim() {
        "" => folder(s)?.with_file_name(own),
        t => match t.strip_prefix("~/").zip(crate::prefs::home()) {
            Some((rest, home)) => home.join(rest),
            None => t.into(),
        },
    };
    let full = path.is_absolute().then_some(path);
    full.ok_or("Enter a full path, such as ~/Desktop/board".into())
}

const CONFIRM: Duration = Duration::from_secs(10);
/// A single export into the project's folder.
pub fn export(s: &mut AppState, id: &str) -> Result<String, String> {
    let dir = folder(s)?;
    let name = safe_name(&s.session.project().name);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = match id {
        "export.gerber" => dir,
        "export.bom" => dir.join("bom.csv"),
        "export.pdf" => dir.join(format!("{name}.pdf")),
        "export.ipc2581" => dir.join(format!("{name}.xml")),
        "export.ipc356" => dir.join(format!("{name}.ipc")),
        "export.odb" => dir.join(format!("{name}-odb.tgz")),
        _ => dir.join(format!("{name}.kicad_pcb")),
    };
    let now = Instant::now();
    let overwrite = local(|l| l.confirm.take()).is_some_and(|(k, until)| k == id && now < until);
    let mut params = json!({"path": path, "overwrite": overwrite});
    if id == "export.pdf" {
        params["what"] = json!("both");
    }
    let v = s.session.execute(id, &params).map_err(|e| {
        if e.code != "exists" {
            return e.message;
        }
        local(|l| l.confirm = Some((id.into(), now + CONFIRM)));
        if id == "export.kicad_pcb" {
            // Overwriting takes all three, also those someone has changed in KiCad.
            return format!(
                "{name}.kicad_pcb exists already. Click again within 10 seconds to replace it, and with it {name}.kicad_pro and {name}.kicad_dru with their design rules."
            );
        }
        "the file already exists. Click again within 10 seconds to overwrite it.".into()
    })?;
    // The 3D view reads the path between "Exported: " and what `kept` adds.
    Ok(format!(
        "Exported: {}{}{}",
        path.display(),
        kept(&v),
        older(&v)
    ))
}
/// Files of an earlier export that nothing has replaced, as a sentence after the result.
pub fn older(reply: &serde_json::Value) -> String {
    let files = reply["other_files"].as_array().into_iter().flatten();
    let names: Vec<_> = files.filter_map(|v| v.as_str()).collect();
    let more = match names.len().saturating_sub(4) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    let first: Vec<_> = names.iter().take(4).copied().collect();
    if first.is_empty() {
        return String::new();
    }
    let first = first.join(", ");
    format!(". Older files are still in the folder, delete them before you send it: {first}{more}")
}
/// The files the command left as they were, and what that means, as sentences after the result.
fn kept(reply: &serde_json::Value) -> String {
    let files = reply["kept"].as_array().into_iter().flatten();
    let names: Vec<_> = files
        .filter_map(|v| std::path::Path::new(v.as_str()?).file_name()?.to_str())
        .collect();
    if names.is_empty() {
        // Gerber files are written whatever the state of the board, so the reply says what is wrong with it.
        let note = reply["note"].as_str();
        return note.map_or_else(String::new, |n| format!(". {n}"));
    }
    // The note of the reply says the same with the parameters of the command.
    format!(
        ". Not replaced, because it was made or changed elsewhere: {}. KiCad checks with the rules in it",
        names.join(", ")
    )
}

const FILES: [(&str, &str); 8] = [
    ("Gerber X2", "copper, mask, paste, silkscreen, outline"),
    ("Drill files", "plated and unplated holes"),
    ("Parts list", "BOM as CSV"),
    ("Pick and place", "positions of the fitted parts"),
    ("PDF", "schematic with parts list, board, fabrication notes"),
    ("Exchange", "IPC-2581, ODB++ and IPC-D-356 netlist"),
    ("KiCad PCB", "the board for other tools"),
    ("3D board", "STEP for mechanical design"),
];
/// Single files: the button, the command, and what the file is called after the name of the project.
const SINGLE: [(&str, &str, &str); 7] = [
    ("Gerber", "export.gerber", "-gerber"),
    ("IPC-2581", "export.ipc2581", ".xml"),
    ("ODB++ folder", "export.odb", "-odb"),
    ("ODB++ .tgz", "export.odb", "-odb.tgz"),
    ("IPC-D-356 netlist", "export.ipc356", ".ipc"),
    ("PDF", "export.pdf", ".pdf"),
    ("STEP", "export.step", ".step"),
];
/// The parts whose 3D model could not be read, as a sentence after the result.
fn without_model(reply: &serde_json::Value) -> String {
    let missing = reply["missing"].as_array().into_iter().flatten();
    let mut names: Vec<_> = missing.filter_map(|m| m["designator"].as_str()).collect();
    // `export.all` tells the same in words, among everything else it left out.
    let left = reply["left_out"].as_array().into_iter().flatten();
    names.extend(left.filter_map(|v| {
        let text = v.as_str()?.strip_prefix("assembly/board.step: ")?;
        Some(text.split_once(" is not in it")?.0)
    }));
    if names.is_empty() {
        return String::new();
    }
    format!(". Parts without a readable 3D model: {}", names.join(", "))
}
fn write(s: &mut AppState, form: &mut Form, go: Go) {
    (form.problem, form.done) = (None, None);
    let path = match chosen(s, &form.folder, "fab") {
        Ok(p) => p,
        Err(e) => {
            form.problem = Some((e, None));
            return;
        }
    };
    let mut params = json!({"path": path, "overwrite": go.overwrite});
    let id = go.one.map_or("export.all", |o| o.0);
    if let Some((_, end)) = go.one {
        if let Err(e) = std::fs::create_dir_all(&path) {
            form.problem = Some((format!("{}: {e}", path.display()), None));
            return;
        }
        let name = safe_name(&s.session.project().name);
        params["path"] = json!(path.join(name + end));
        if id == "export.pdf" {
            params["what"] = json!("both");
        }
    } else {
        params["force"] = json!(go.force);
    }
    match s.session.execute(id, &params) {
        Ok(v) if go.one.is_some() => {
            let to = params["path"].as_str().unwrap_or_default();
            form.done = Some(format!(
                "Written: {to}{}{}{}",
                without_model(&v),
                kept(&v),
                older(&v)
            ));
        }
        Ok(v) => {
            let n = v["files"].as_array().map_or(0, Vec::len);
            form.done = Some(format!(
                "{} written to {}{}{}{}",
                cc_look::text::count(n, "file"),
                path.display(),
                without_model(&v),
                kept(&v),
                older(&v)
            ));
        }
        Err(e) => {
            let retry = match e.code.as_str() {
                "exists" => {
                    let overwrite = true;
                    Some((Go { overwrite, ..go }, "Replace the files"))
                }
                "not_ready" => Some((Go { force: true, ..go }, "Export anyway")),
                _ => None,
            };
            let text = match e.code.as_str() {
                "exists" if go.one.is_some() => "This file is already in the folder.".into(),
                "exists" => "The folder already holds output files. Replacing them also replaces the KiCad project and rules files in it, with any change made there.".into(),
                "not_ready" => {
                    "The board still has design rule errors or missing connections.".into()
                }
                _ => e.message,
            };
            form.problem = Some((text, retry));
        }
    }
}

pub fn show(ctx: &egui::Context, s: &mut AppState) {
    let p = s.session.project().clone();
    let Some(b) = &p.board else {
        local(|l| l.window = None);
        return;
    };
    let mut form = local(|l| std::mem::take(&mut l.output));
    let mut go = None;
    let mut leave = false;
    let open = shell::window(ctx, "export", "Export for manufacturing", 520.0, |ui| {
        dock::tabs(
            ui,
            &["Export", "Output jobs", "Fabrication notes"],
            &mut form.tab,
        );
        if form.tab == 2 {
            notes::show(ui, s, &mut form.refused);
            return;
        }
        let own = if form.tab == 1 { "jobs" } else { "fab" };
        let own = chosen(s, "", own)
            .map(|f| f.display().to_string())
            .unwrap_or_default();
        let mut text = if form.folder.is_empty() {
            own.clone()
        } else {
            form.folder.clone()
        };
        let typed = forms::text_row(ui, "Folder", &mut text);
        if crate::pick::browse(ui, s, crate::pick::Pick::Folder, &mut text) || typed {
            form.folder = if text == own { String::new() } else { text };
            form.problem = None;
        }
        if form.tab == 1 {
            jobs::show(ui, s, &mut form.jobs, &form.folder);
            return;
        }
        dock::section(ui, "Files", |ui| {
            for (name, what) in FILES {
                forms::info_row(ui, name, what);
            }
        });
        dock::section(ui, "State of the board", |ui| {
            let current = local(|l| l.check.is_current(&p));
            let errors = s
                .board
                .findings
                .iter()
                .filter(|f| f.severity == Severity::Error);
            let (n, open) = (errors.count(), s.board.rats.as_ref().map_or(0, |r| r.len()));
            if !current {
                dock::note(ui, Tone::Busy, "The design rules are being checked…");
            } else if let Some(e) = local(|l| l.failed.clone()) {
                dock::note(ui, Tone::Error, &format!("The check failed: {e}"));
            } else if n > 0 {
                dock::note(
                    ui,
                    Tone::Error,
                    &cc_look::text::count(n, "design rule error"),
                );
                if forms::push_button(ui, "Show them", false) {
                    super::left::open(s, super::left::Shown::Checks);
                    leave = true;
                }
            } else {
                dock::note(ui, Tone::Good, "No design rule errors");
            }
            if current && open > 0 {
                dock::note(
                    ui,
                    Tone::Warning,
                    &format!("Not routed: {}", cc_look::text::count(open, "connection")),
                );
            }
            if stale(b) {
                dock::note(
                    ui,
                    Tone::Warning,
                    "Zones are out of date; they must be refilled first.",
                );
                if forms::push_button(ui, "Refill zones", false) {
                    action(s, "pour.fill");
                }
            }
        });
        if let Some((text, retry)) = &form.problem {
            let tone = if retry.is_some() {
                Tone::Warning
            } else {
                Tone::Error
            };
            dock::note(ui, tone, text);
            if let Some((g, label)) = retry
                && forms::push_button(ui, label, true)
            {
                go = Some(*g);
            }
        }
        if let Some(text) = &form.done {
            dock::note(ui, Tone::Good, text);
        }
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!stale(b), |ui| {
                let first = !matches!(form.problem, Some((_, Some(_))));
                if forms::push_button(ui, "Export everything", first) {
                    go = Some(Go::default());
                }
            });
        });
        dock::section(ui, "Single files for the fab or the assembler", |ui| {
            ui.add_enabled_ui(!stale(b), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if forms::push_button(ui, "Panel…", false) {
                        crate::panel::ask();
                        leave = true;
                    }
                    for (label, id, end) in SINGLE {
                        if forms::push_button(ui, label, false) {
                            go = Some(Go {
                                one: Some((id, end)),
                                ..Default::default()
                            });
                        }
                    }
                });
            });
        });
    });
    if let Some(go) = go {
        write(s, &mut form, go);
    }
    local(|l| {
        l.output = form;
        if !open || leave {
            l.window = None;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_are_safe() {
        assert_eq!(safe_name("../a/b"), "___a_b");
        assert_eq!(safe_name(""), "board");
        assert_eq!(safe_name("aux"), "_aux");
    }
    #[test]
    fn parts_without_a_model_are_named() {
        assert_eq!(without_model(&json!({"missing": []})), "");
        let text = without_model(&json!({"missing": [{"designator": "U1"}, {"designator": "J2"}]}));
        assert!(text.ends_with("3D model: U1, J2"), "{text}");
        let left = json!([
            "fab/x: other",
            "assembly/board.step: U3 is not in it, no file"
        ]);
        assert!(without_model(&json!({"left_out": left})).ends_with("3D model: U3"));
    }
    #[test]
    fn older_files_are_named() {
        assert_eq!(older(&json!({"other_files": []})), "");
        let v = json!({"other_files": ["a", "b", "c", "d", "e"]});
        assert!(older(&v).ends_with(": a, b, c, d and 1 more"));
    }
    #[test]
    fn a_kept_file_is_named() {
        assert_eq!(kept(&json!({"files": []})), "");
        assert_eq!(kept(&json!({"note": "Not ready: x"})), ". Not ready: x");
        let v = json!({"files": [], "kept": ["/a/b.kicad_pro"], "note": "x"});
        assert!(kept(&v).contains("elsewhere: b.kicad_pro."), "{}", kept(&v));
        assert_eq!(kept(&json!({"files": []})), "");
    }
    #[test]
    fn asks_before_it_writes_a_bad_board_or_over_files() {
        let dir = std::env::temp_dir().join(format!("cc-pcb-output-{}", std::process::id()));
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        let mut f = Form {
            folder: "relative/path".into(),
            ..Default::default()
        };
        write(&mut s, &mut f, Go::default());
        assert!(f.problem.take().unwrap().0.contains("full path"));
        f.folder = dir.display().to_string();
        write(&mut s, &mut f, Go::default());
        let (text, go) = f.problem.clone().unwrap();
        // The sample is not routed.
        let force = Go {
            force: true,
            ..Default::default()
        };
        assert_eq!(go, Some((force, "Export anyway")), "{text}");
        assert!(!dir.exists());
        write(&mut s, &mut f, force);
        assert!(f.done.is_some(), "{:?}", f.problem);
        write(&mut s, &mut f, force);
        let again = Go {
            force: true,
            overwrite: true,
            ..Default::default()
        };
        assert_eq!(
            f.problem.clone().unwrap().1,
            Some((again, "Replace the files"))
        );
        write(&mut s, &mut f, again);
        assert!(f.done.is_some(), "{:?}", f.problem);
        for (label, id, end) in SINGLE {
            let one = Go {
                one: Some((id, end)),
                ..Default::default()
            };
            write(&mut s, &mut f, one);
            assert!(f.done.is_some(), "{label}: {:?}", f.problem);
            write(&mut s, &mut f, one);
            let (go, _) = f.problem.clone().unwrap().1.expect(label);
            write(&mut s, &mut f, go);
            assert!(f.done.is_some(), "{label}: {:?}", f.problem);
            assert!(
                dir.join(safe_name(&s.session.project().name) + end)
                    .exists()
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
