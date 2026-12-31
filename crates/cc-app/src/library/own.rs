//! The user's own libraries: their parts, the menu and the dragging of parts between them and the project, old versions,
//! and what differs from the libraries.
use super::draft::Draft;
use super::props::{finish, group};
use super::{Library, Panel};
use crate::parts_panel::{self, Latest};
use crate::state::AppState;
use cc_library::own::{self, Compared, Old};
use cc_look::Tokens;
use cc_model::*;
use cc_ui::forms::{check_row, choice_row, push_button, text_row};
use cc_ui::shell::Tone;
use cc_ui::{dock, tree};
use egui::{Response, Ui};
use serde_json::{Value, json};

/// What the form remembers; it is read again when `read_at` is another state or `None`.
#[derive(Default)]
pub struct Form {
    names: Vec<String>,
    at: usize,
    name: String,
    note: String,
    replace: bool,
    /// The parts of the library `at` and the one that is selected.
    parts: Vec<String>,
    part: Option<String>,
    versions: Vec<Old>,
    /// The revision, the library and the "Library:Part" of the part on screen that the lists belong to.
    read_at: Option<(u64, usize, String)>,
    comparing: Latest<Result<Vec<Compared>, String>>,
    /// The revision that was compared, and the parts that differ.
    differ: Option<(u64, Vec<Compared>)>,
    /// Chosen in this frame; it runs when everything is drawn.
    pub step: Option<Step>,
    /// What the button on the last notice does.
    again: Option<Step>,
}
impl Form {
    pub fn names(&self) -> &[String] {
        &self.names
    }
    #[cfg(test)]
    pub fn choose(&mut self, name: &str) -> bool {
        let at = self.names.iter().position(|n| n == name);
        self.at = at.unwrap_or(self.at);
        at.is_some()
    }
    fn library(&self) -> Option<&str> {
        self.names.get(self.at).map(String::as_str)
    }
}
/// A command with its parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct Step(&'static str, Value);
impl Step {
    pub fn add(part: &str) -> Self {
        Step("library.add", json!({ "part": part }))
    }
    fn store(id: PartId, library: &str) -> Self {
        Step("library.store", json!({"part": id, "library": library}))
    }
    fn copy(part: &str, library: &str, take: bool) -> Self {
        let q = json!({"part": part, "library": library, "move": take});
        Step("library.copy", q)
    }
}
/// A row of a list of parts.
#[derive(Clone, Debug, PartialEq)]
pub enum Thing {
    Project(PartId),
    /// "Library:Part", or the name of a built-in part.
    Library(String),
}
/// Gives a row its menu and lets it be dragged; `own` are the names of the user's libraries.
pub fn offer(r: &Response, name: &str, thing: Thing, own: &[String]) -> Option<Step> {
    let mut step = None;
    r.context_menu(|ui| {
        Tokens::menu(ui);
        ui.set_min_width(200.0);
        step = entries(ui, &thing, own);
    });
    if r.dragged() {
        r.ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        if let Some(at) = r.ctx.pointer_interact_pos() {
            cc_ui::shell::drag_label(&r.ctx, at, name);
        }
    }
    r.dnd_set_drag_payload(thing);
    step
}
/// The part that was dropped on this dock, if it can be used here. Marks the dock while one is above it.
pub fn dropped(ui: &Ui, good: impl Fn(&Thing) -> bool) -> Option<Thing> {
    let thing = egui::DragAndDrop::payload::<Thing>(ui.ctx())?;
    let area = ui.max_rect();
    let here = ui
        .ctx()
        .pointer_interact_pos()
        .is_some_and(|p| area.contains(p));
    if !here || !good(&thing) {
        return None;
    }
    cc_ui::shell::drop_mark(ui, area);
    if !ui.input(|i| i.pointer.any_released()) {
        return None;
    }
    egui::DragAndDrop::clear_payload(ui.ctx());
    Some((*thing).clone())
}
fn entries(ui: &mut Ui, thing: &Thing, own: &[String]) -> Option<Step> {
    let mut step = None;
    let mut to = |ui: &mut Ui, title: &str, not: &str, make: &dyn Fn(&str) -> Step| {
        let all: Vec<_> = own.iter().filter(|n| *n != not).collect();
        ui.add_enabled_ui(!all.is_empty(), |ui| {
            ui.menu_button(title, |ui| {
                Tokens::menu(ui);
                for name in all {
                    if ui.button(name).clicked() {
                        step = Some(make(name));
                    }
                }
            })
            .response
            .on_disabled_hover_text("Make a library first: My libraries in the toolbar.");
        });
    };
    match thing {
        Thing::Project(id) => to(ui, "Save to library", "", &|l| Step::store(*id, l)),
        Thing::Library(part) => {
            let from = part.split_once(':').map_or("", |x| x.0);
            let mine = own.iter().any(|n| n == from);
            let add = ui.button("Add to project").clicked();
            if !from.is_empty() {
                to(ui, "Copy to library", from, &|l| Step::copy(part, l, false));
            }
            if mine {
                to(ui, "Move to library", from, &|l| Step::copy(part, l, true));
                ui.separator();
                if ui.button("Remove from library").clicked() {
                    step = Some(Step("library.remove", json!({ "part": part })));
                }
            }
            if add {
                step = Some(Step::add(part));
            }
        }
    }
    step
}
/// Reads the lists again if the project or the libraries changed.
pub fn read(s: &mut AppState) {
    let p = s.session.project();
    let id = s.library.drafts.last().and_then(|d| d.id);
    let part = id.and_then(|id| p.parts.get(&id));
    let from = part.and_then(|x| x.fields.get("library"));
    let from = from.cloned().unwrap_or_default();
    let (revision, f) = (s.session.revision(), &mut s.library.own);
    if f.read_at
        .as_ref()
        .is_some_and(|r| (r.0, r.1, &r.2) == (revision, f.at, &from))
    {
        return;
    }
    let other = f.read_at.as_ref().is_none_or(|r| r.2 != from);
    let root = own::root().unwrap_or_default();
    let now = f.library().map(str::to_string);
    let all = own::Library::all(&root);
    f.names = all.iter().map(|l| l.name.clone()).collect();
    f.versions.clear();
    let from_library = from
        .split_once(':')
        .filter(|_| other)
        .map(|x| x.0.to_string());
    let at = |n: Option<String>| f.names.iter().position(|x| Some(x) == n.as_ref());
    // The library of the part on screen, once; then the one the user chose.
    f.at = at(from_library).or_else(|| at(now)).unwrap_or(0);
    let parts = all.get(f.at).map(own::Library::parts);
    let problem;
    (f.parts, problem) = match parts {
        Some(Ok(parts)) => (parts, None),
        Some(Err(e)) => (Vec::new(), Some(e)),
        None => (Vec::new(), None),
    };
    if f.part.as_ref().is_some_and(|p| !f.parts.contains(p)) {
        f.part = None;
    }
    if let Some((library, name)) = from.split_once(':')
        && let Some(l) = all.iter().find(|l| l.name == library)
    {
        f.versions = l.versions(name);
    }
    f.read_at = Some((revision, f.at, from));
    if let Some(e) = problem {
        s.fail(format!("The library could not be read: {e}"));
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
    if let Some(r) = f.comparing.poll() {
        match r {
            Ok(all) => f.differ = Some((revision, all)),
            Err(e) => s.fail(e),
        }
    }
    let mut run: Option<Step> = None;
    dock::title(ui, "My libraries", None);
    let mut close = false;
    group(ui, |ui| {
        ui.weak(
            "Your own libraries are KiCad files in one folder, so other programs read them too.",
        );
        if f.names.is_empty() {
            text_row(ui, "Name", &mut f.name);
            if push_button(ui, "Create library", true) {
                run = Some(Step("library.create", json!({"library": f.name.trim()})));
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
        let done = finish(ui, "Save to library", part.is_some());
        close = done == Some(false);
        if let (Some(true), Some(id), Some(library)) = (done, id, f.library()) {
            let mut step = Step::store(id, library);
            step.1["note"] = json!(f.note);
            step.1["overwrite"] = json!(f.replace);
            run = Some(step);
        }
    });
    if !f.names.is_empty() {
        let title = format!("Parts in {}", f.library().unwrap_or_default());
        dock::list_section(ui, &title, |ui| parts(ui, &mut f, &mut run));
        dock::section(ui, "Name of the library", |ui| {
            text_row(ui, "Name", &mut f.name);
            ui.horizontal(|ui| {
                let now = f.library().unwrap_or_default();
                if push_button(ui, "New library", false) {
                    run = Some(Step("library.create", json!({"library": f.name.trim()})));
                }
                if push_button(ui, &format!("Rename {now}"), false) {
                    let q = json!({"library": now, "name": f.name.trim()});
                    run = Some(Step("library.rename", q));
                }
            });
        });
    }
    if !f.versions.is_empty() {
        dock::section(ui, "Old versions", |ui| {
            for old in &f.versions {
                let text = [date(&old.version).as_str(), old.note.as_str()].join("  ");
                ui.label(text.trim());
                let restore = ui.push_id(&old.replaced, |ui| push_button(ui, "Restore", false));
                if restore.inner {
                    let q = json!({"part": from, "version": old.replaced});
                    run = Some(Step("library.restore", q));
                }
            }
        });
    }
    dock::section(ui, "Project and libraries", |ui| {
        differences(ui, &mut f, &p, revision, &mut run);
    });
    if let Some(library) = f.library() {
        match dropped(ui, |_| true) {
            Some(Thing::Project(id)) => run = Some(Step::store(id, library)),
            Some(Thing::Library(id)) => run = Some(Step::copy(&id, library, false)),
            None => {}
        }
    }
    if close {
        s.library.panel = Panel::Properties;
    } else {
        s.library.panel = Panel::Own;
    }
    f.step = run.or(f.step.take());
    s.library.own = f;
}
/// The parts of the chosen library with what can be done to the selected one.
fn parts(ui: &mut Ui, f: &mut Form, run: &mut Option<Step>) {
    let library = f.library().unwrap_or_default().to_string();
    if f.parts.is_empty() {
        dock::empty(
            ui,
            "No parts yet. Drag one here from the project, or save the open part.",
            None,
        );
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("own_parts")
        .max_height(200.0)
        .auto_shrink([false, true])
        .show_rows(ui, Tokens::CONTROL, f.parts.len(), |ui, range| {
            for name in f.parts.get(range).unwrap_or_default() {
                let row = tree::Entry {
                    icon: "component",
                    title: name,
                    selected: f.part.as_ref() == Some(name),
                    ..Default::default()
                };
                let r = tree::entry_with(ui, &row, egui::Sense::click_and_drag());
                if r.clicked() || r.secondary_clicked() {
                    f.part = Some(name.clone());
                }
                let thing = Thing::Library(format!("{library}:{name}"));
                *run = offer(&r, name, thing, &f.names).or(run.take());
            }
        });
    dock::rows(ui, |ui| {
        ui.add_enabled_ui(f.part.is_some(), |ui| {
            let id = format!("{library}:{}", f.part.as_deref().unwrap_or_default());
            ui.horizontal_wrapped(|ui| {
                if push_button(ui, "Add to project", false) {
                    *run = Some(Step::add(&id));
                }
                for (label, take) in [("Copy to", false), ("Move to", true)] {
                    let own: Vec<_> = f.names.iter().filter(|n| **n != library).collect();
                    let menu = ui.add_enabled_ui(!own.is_empty(), |ui| {
                        cc_ui::forms::menu_button(ui, label, |ui| {
                            for name in own {
                                if cc_ui::forms::menu_item(ui, name) {
                                    *run = Some(Step::copy(&id, name, take));
                                }
                            }
                        });
                    });
                    let why = "There is no other library to put it into.";
                    menu.response.on_disabled_hover_text(why);
                }
                if push_button(ui, "Remove", false) {
                    *run = Some(Step("library.remove", json!({ "part": id })));
                }
            });
        });
    });
}
fn differences(
    ui: &mut Ui,
    f: &mut Form,
    p: &std::sync::Arc<Project>,
    revision: u64,
    run: &mut Option<Step>,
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
            *run = Some(Step("library.update", json!({"parts": [c.id]})));
        }
    }
    if all.iter().filter(|c| c.part.is_some()).count() > 1 && push_button(ui, "Update all", false) {
        *run = Some(Step("library.update", json!({})));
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
/// Runs the button on the last notice.
pub fn again(s: &mut AppState) {
    if let Some(step) = s.library.own.again.take() {
        run(s, step);
    }
}
pub fn run(s: &mut AppState, Step(mut id, mut v): Step) {
    // Built-in parts are in no library that the command knows.
    let builtin = parts_panel::builtin().iter().find(|x| v["part"] == x.name);
    if let Some(part) = builtin.filter(|_| id == "library.add") {
        (id, v) = ("library.part_save", json!({ "part": part }));
    }
    if ["library.copy", "library.add"].contains(&id) && s.has_libraries().is_none() {
        s.warn("The installed libraries are still being read. Try again in a moment.");
        return;
    }
    let out = match s.session.execute(id, &v) {
        Ok(out) => out,
        Err(e) => {
            let mut text = e.message;
            if e.code == "exists" && v.get("library").is_some() {
                v["overwrite"] = json!(true);
                text = "The library has a part of this name. Replacing it keeps the old one as a version.".into();
                s.library.own.again = Some(Step(id, v));
                s.action = Some(("Replace", "library.again"));
            }
            return s.warn(text);
        }
    };
    let p = s.session.project().clone();
    let part = out["part"].as_str().unwrap_or_default();
    let l: &mut Library = &mut s.library;
    // The lists are read again; the library that was chosen stays.
    if let Some(read) = &mut l.own.read_at {
        read.0 = u64::MAX;
    }
    let mut undo = None;
    let text = match id {
        "library.create" | "library.rename" => {
            l.own.name.clear();
            let name = out["library"].as_str().unwrap_or_default();
            l.own.names = vec![name.into()];
            l.own.at = 0;
            let verb = if id == "library.create" {
                "Created"
            } else {
                "Renamed to"
            };
            format!("{verb}: {name}")
        }
        "library.store" => {
            l.own.note.clear();
            l.own.replace = false;
            format!("Saved to {part}")
        }
        "library.copy" if v["move"] == json!(true) => format!("Moved: {part}"),
        "library.copy" => format!("Copied: {part}"),
        "library.add" | "library.part_save" => {
            let id = out["id"].as_str().map(str::to_string);
            if let Some(id) = id.and_then(|x| PartId::try_from(x).ok()) {
                l.pick_id(&p, id);
            }
            (l.installed, l.panel) = (false, Panel::Properties);
            "Added to the project".into()
        }
        "library.remove" => {
            let from = v["part"].as_str().unwrap_or_default();
            let old = from.split_once(':').and_then(|(library, name)| {
                let l = own::Library::open(&own::root()?, library).ok()?;
                Some(l.versions(name).first()?.replaced.clone())
            });
            undo = old.map(|t| Step("library.restore", json!({"part": from, "version": t})));
            format!("Removed: {from}")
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
    };
    if undo.is_some() {
        s.action = Some(("Put back", "library.again"));
    }
    l.own.again = undo;
    (s.notice, s.tone) = (Some(text), Some(Tone::Good));
    // The part on screen follows the project.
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
