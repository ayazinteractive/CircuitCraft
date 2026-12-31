//! The form for the user's own libraries: save the part, its versions, and what differs from the libraries.
use super::draft::Draft;
use super::props::{finish, group};
use super::{Library, Panel};
use crate::parts_panel::Latest;
use crate::state::AppState;
use cc_library::own::{self, Compared, Old};
use cc_model::*;
use cc_ui::dock;
use cc_ui::forms::{check_row, choice_row, push_button, text_row};
use cc_ui::shell::Tone;
use egui::Ui;
use serde_json::{Value, json};

/// What the form remembers; it is read again when `read_at` is another revision or `None`.
#[derive(Default)]
pub struct Form {
    names: Vec<String>,
    at: usize,
    name: String,
    note: String,
    replace: bool,
    versions: Vec<Old>,
    /// The revision and the "Library:Part" that `names` and `versions` belong to.
    read_at: Option<(u64, String)>,
    comparing: Latest<Result<Vec<Compared>, String>>,
    /// The revision that was compared, and the parts that differ.
    differ: Option<(u64, Vec<Compared>)>,
}
fn read(f: &mut Form, revision: u64, part: &str) {
    let now = Some((revision, part.to_string()));
    if f.read_at == now {
        return;
    }
    f.read_at = now;
    let root = own::root().unwrap_or_default();
    f.names = own::Library::all(&root)
        .into_iter()
        .map(|l| l.name)
        .collect();
    f.at = f.at.min(f.names.len().saturating_sub(1));
    f.versions.clear();
    if let Some((library, name)) = part.split_once(':') {
        if let Some(i) = f.names.iter().position(|n| n == library) {
            f.at = i;
        }
        let open = own::Library::open(&root, library);
        f.versions = open.map_or_else(|_| Vec::new(), |l| l.versions(name));
    }
}
/// Compares in the background: reading the libraries of many parts takes a moment.
fn compare(ctx: &egui::Context, f: &mut Form, p: &std::sync::Arc<Project>) {
    let p = p.clone();
    f.comparing.ask(ctx, move || {
        let index = cc_library::shared().ok_or("The installed libraries are not ready yet.")?;
        let all = own::compare(&p, &index, &Cancel::default());
        let mut all = all.ok_or("Comparing the parts was cancelled.")?;
        all.retain(|c| !c.differences.is_empty());
        Ok(all)
    });
}
pub fn show(ui: &mut Ui, s: &mut AppState) {
    let p = s.session.project().clone();
    let revision = s.session.revision();
    let open = s.library.drafts.last();
    let id = open.filter(|d| !d.dirty()).and_then(|d| d.id);
    let part = id.and_then(|id| p.parts.get(&id));
    let from = part.and_then(|x| x.fields.get("library"));
    let from = from.cloned().unwrap_or_default();
    let mut f = std::mem::take(&mut s.library.own);
    read(&mut f, revision, &from);
    if let Some(r) = f.comparing.poll() {
        match r {
            Ok(all) => f.differ = Some((revision, all)),
            Err(e) => s.fail(e),
        }
    }
    let mut run: Option<(&str, Value)> = None;
    dock::title(ui, "My libraries", None);
    let mut close = false;
    group(ui, |ui| {
        ui.weak(
            "Your own libraries are KiCad files in one folder, so other programs read them too.",
        );
        if f.names.is_empty() {
            text_row(ui, "Name", &mut f.name);
            if push_button(ui, "Create library", true) {
                run = Some(("library.create", json!({"library": f.name})));
            }
            close = push_button(ui, "Close", false);
            return;
        }
        let names: Vec<&str> = f.names.iter().map(String::as_str).collect();
        choice_row(ui, "Library", &names, &mut f.at);
        text_row(ui, "What changed", &mut f.note);
        check_row(ui, "Replace the part of this name", &mut f.replace);
        if part.is_none() {
            ui.weak("Save the part in the project first; then it can go into a library.");
        }
        let mut done = None;
        ui.add_enabled_ui(part.is_some(), |ui| done = finish(ui, "Save to library"));
        close = done == Some(false) || part.is_none() && push_button(ui, "Close the form", false);
        if let (Some(true), Some(id), Some(library)) = (done, id, f.names.get(f.at)) {
            run = Some((
                "library.store",
                json!({"part": id, "library": library, "note": f.note, "overwrite": f.replace}),
            ));
        }
    });
    if !f.names.is_empty() {
        dock::section(ui, "New library", |ui| {
            text_row(ui, "Name", &mut f.name);
            if push_button(ui, "Create library", false) {
                run = Some(("library.create", json!({"library": f.name})));
            }
        });
    }
    if !f.versions.is_empty() {
        dock::section(ui, "Old versions", |ui| {
            for old in &f.versions {
                let text = [date(&old.version).as_str(), old.note.as_str()].join("  ");
                ui.label(text.trim());
                let restore = ui.push_id(&old.replaced, |ui| push_button(ui, "Restore", false));
                if restore.inner {
                    run = Some((
                        "library.restore",
                        json!({"part": from, "version": old.replaced}),
                    ));
                }
            }
        });
    }
    dock::section(ui, "Project and libraries", |ui| {
        differences(ui, &mut f, &p, revision, &mut run);
    });
    if close {
        s.library.panel = Panel::Properties;
    } else {
        s.library.panel = Panel::Own;
    }
    s.library.own = f;
    if let Some((id, v)) = run {
        apply(s, id, v);
    }
}
fn differences(
    ui: &mut Ui,
    f: &mut Form,
    p: &std::sync::Arc<Project>,
    revision: u64,
    run: &mut Option<(&str, Value)>,
) {
    if f.comparing.busy() {
        cc_ui::shell::progress(ui, "Comparing the parts…");
        return;
    }
    if push_button(ui, "Compare all parts", false) {
        compare(ui.ctx(), f, p);
    }
    let Some((_, all)) = f.differ.as_ref().filter(|d| d.0 == revision) else {
        ui.weak("Shows which parts of this project differ from their library.");
        return;
    };
    if all.is_empty() {
        dock::note(ui, Tone::Good, "Every part is as its library has it.");
        return;
    }
    for c in all {
        ui.strong(&c.name);
        for d in c.differences.iter().take(12) {
            ui.label(d);
        }
        let update = ui.push_id(c.id, |ui| push_button(ui, "Update this part", false));
        if update.inner && c.part.is_some() {
            *run = Some(("library.update", json!({"parts": [c.id]})));
        }
    }
    if all.iter().filter(|c| c.part.is_some()).count() > 1 && push_button(ui, "Update all", false) {
        *run = Some(("library.update", json!({})));
    }
}
/// "20261231T101500" as people write it.
fn date(t: &str) -> String {
    let get = |r| t.get(r).unwrap_or_default();
    if t.len() < 13 {
        return t.into();
    }
    let (day, time) = ([get(0..4), get(4..6), get(6..8)], [get(9..11), get(11..13)]);
    format!("{} {} UTC", day.join("-"), time.join(":"))
}
fn apply(s: &mut AppState, id: &str, v: Value) {
    let Some(out) = s.run(id, v) else { return };
    let l: &mut Library = &mut s.library;
    l.own.read_at = None;
    s.notice = Some(match id {
        "library.create" => {
            l.own.name.clear();
            format!("Created: {}", out["path"].as_str().unwrap_or_default())
        }
        "library.store" => {
            l.own.note.clear();
            l.own.replace = false;
            format!("Saved to {}", out["part"].as_str().unwrap_or_default())
        }
        "library.restore" => {
            "The library has the old version again. Compare the parts to take it over.".into()
        }
        _ => {
            let n = out["updated"].as_array().map_or(0, Vec::len);
            format!(
                "Updated parts: {n}. Update the board from the schematic to change it there too."
            )
        }
    });
    // The part on screen follows the project.
    let p = s.session.project().clone();
    if let Some(d) = s.library.drafts.last_mut().filter(|d| !d.dirty())
        && let Some((id, part)) = d.id.and_then(|id| Some((id, p.parts.get(&id)?)))
    {
        *d = Draft::open(id, part);
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn dates_are_readable() {
        assert_eq!(super::date("20261231T101500"), "2026-12-31 10:15 UTC");
        assert_eq!(super::date("old"), "old");
    }
}
