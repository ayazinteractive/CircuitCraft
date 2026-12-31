//! Writing files for manufacturing: the window for everything at once, and the single exports.
use super::{action, local, stale};
use crate::state::AppState;
use cc_model::*;
use cc_ui::{dock, forms, shell, shell::Tone};
use serde_json::json;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The output window.
#[derive(Default)]
pub struct Form {
    /// Empty: the project's own folder.
    folder: String,
    /// Why nothing was written, and whether trying again may go on anyway.
    problem: Option<(String, Option<Go>)>,
    done: Option<String>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Go {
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
        n.trim().into()
    }
}
fn folder(s: &AppState) -> Result<PathBuf, String> {
    let home = std::env::home_dir().ok_or("HOME is not set. Set it and restart the app.")?;
    let name = safe_name(&s.session.project().name);
    Ok(home.join("Documents/CircuitCraft").join(name).join("fab"))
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
        _ => dir.join(format!("{name}.kicad_pcb")),
    };
    let now = Instant::now();
    let overwrite = local(|l| l.confirm.take()).is_some_and(|(k, until)| k == id && now < until);
    let mut params = json!({"path": path, "overwrite": overwrite});
    if id == "export.pdf" {
        params["what"] = json!("both");
    }
    s.session.execute(id, &params).map_err(|e| {
        if e.code != "exists" {
            return e.message;
        }
        local(|l| l.confirm = Some((id.into(), now + CONFIRM)));
        "the file already exists. Click again within 10 seconds to overwrite it.".into()
    })?;
    Ok(format!("Exported: {}", path.display()))
}

const FILES: [(&str, &str); 6] = [
    ("Gerber X2", "copper, mask, paste, silkscreen, outline"),
    ("Drill files", "plated and unplated holes"),
    ("Parts list", "BOM as CSV"),
    ("Pick and place", "positions of the fitted parts"),
    ("PDF", "schematic and board"),
    ("KiCad PCB", "the board for other tools"),
];
fn write(s: &mut AppState, form: &mut Form, go: Go) {
    let path = match form.folder.trim() {
        "" => folder(s),
        t => Ok(match t.strip_prefix("~/").zip(std::env::home_dir()) {
            Some((rest, home)) => home.join(rest),
            None => t.into(),
        }),
    };
    (form.problem, form.done) = (None, None);
    let path = match path {
        Ok(p) if p.is_absolute() => p,
        Ok(_) => {
            form.problem = Some(("Enter a full path, such as ~/Desktop/board".into(), None));
            return;
        }
        Err(e) => {
            form.problem = Some((e, None));
            return;
        }
    };
    let params = json!({"path": path, "overwrite": go.overwrite, "force": go.force});
    match s.session.execute("export.all", &params) {
        Ok(v) => {
            let n = v["files"].as_array().map_or(0, Vec::len);
            form.done = Some(format!("{n} files written to {}", path.display()));
        }
        Err(e) => {
            let retry = match e.code.as_str() {
                "exists" => Some(Go {
                    overwrite: true,
                    ..go
                }),
                "not_ready" => Some(Go { force: true, ..go }),
                _ => None,
            };
            let text = match e.code.as_str() {
                "exists" => "The folder already holds output files.".into(),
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
        let own = folder(s)
            .map(|f| f.display().to_string())
            .unwrap_or_default();
        let mut text = if form.folder.is_empty() {
            own.clone()
        } else {
            form.folder.clone()
        };
        if forms::text_row(ui, "Folder", &mut text) {
            form.folder = if text == own { String::new() } else { text };
            form.problem = None;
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
                dock::note(ui, Tone::Error, &format!("{n} design rule errors"));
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
                    &format!("{open} connections are not routed"),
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
            dock::note(ui, Tone::Error, text);
            if let Some(g) = retry {
                let was = Go {
                    overwrite: true,
                    ..Default::default()
                };
                let label = if *g == was {
                    "Replace the files"
                } else {
                    "Export anyway"
                };
                if forms::push_button(ui, label, false) {
                    go = Some(*g);
                }
            }
        }
        if let Some(text) = &form.done {
            dock::note(ui, Tone::Good, text);
        }
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!stale(b), |ui| {
                if forms::push_button(ui, "Export everything", true) {
                    go = Some(Go::default());
                }
            });
            if forms::push_button(ui, "PDF only", false) {
                action(s, "export.pdf");
            }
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
            overwrite: false,
        };
        assert_eq!(go, Some(force), "{text}");
        assert!(!dir.exists());
        write(&mut s, &mut f, force);
        assert!(f.done.is_some(), "{:?}", f.problem);
        write(&mut s, &mut f, force);
        let again = Go {
            force: true,
            overwrite: true,
        };
        assert_eq!(f.problem.clone().unwrap().1, Some(again));
        write(&mut s, &mut f, again);
        assert!(f.done.is_some(), "{:?}", f.problem);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
