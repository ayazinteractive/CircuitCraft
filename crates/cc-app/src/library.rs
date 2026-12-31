//! The part editor. It works on drafts: the project changes only through `library.part_save`.
mod draft;
mod view;
pub use view::show;

use crate::state::AppState;
use cc_canvas::{board, schematic};
use cc_model::*;
use cc_ui::shell::{Button, Section, Tab};
use draft::{Draft, Sel};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Tool {
    #[default]
    Select,
    Line,
    Rect,
}
#[derive(Default)]
pub struct Library {
    builtin: Vec<Part>,
    /// The last one is open; the others are kept because they have unsaved changes.
    drafts: Vec<Draft>,
    sel: Option<Sel>,
    tool: Tool,
    query: String,
    /// The path typed in the import panel; `None`: the panel is closed.
    import: Option<String>,
    /// The item being dragged and where it was grabbed.
    drag: Option<(Sel, Pt)>,
    /// Where the line or rectangle being drawn starts.
    corner: Option<Pt>,
    /// A ribbon click waits here until the form has committed the text field that loses focus.
    queued: Option<String>,
    symbol: schematic::State,
    footprint: board::State,
}
impl Library {
    /// Follows the project: drafts without changes are read again, and one is always open.
    fn sync(&mut self, p: &Project) {
        if self.builtin.is_empty() {
            self.builtin = samples::parts();
        }
        self.drafts.retain_mut(|d| {
            let Some(id) = d.id.filter(|_| !d.dirty()) else {
                return true;
            };
            let Some(part) = p.parts.get(&id) else {
                return false;
            };
            if *part != d.base {
                *d = Draft::open(id, part);
            }
            true
        });
        if self.drafts.is_empty() {
            let first = p.parts.iter().next();
            self.pick(first.map_or_else(Draft::blank, |(id, x)| Draft::open(*id, x)));
        }
    }
    fn pick(&mut self, d: Draft) {
        self.drafts.retain(Draft::dirty);
        self.drafts.push(d);
        self.sel = None;
        self.drag = None;
        self.symbol.fitted = false;
        self.footprint.fitted = false;
    }
    /// Opens a project part, or goes back to its unsaved draft.
    fn pick_id(&mut self, p: &Project, id: PartId) {
        if let Some(i) = self.drafts.iter().position(|d| d.id == Some(id)) {
            let d = self.drafts.remove(i);
            self.pick(d);
        } else if let Some(x) = p.parts.get(&id) {
            self.pick(Draft::open(id, x));
        }
    }
    fn names(&self, p: &Project) -> Vec<String> {
        let drafts = self.drafts.iter().map(|d| &d.part);
        let all = p.parts.values().chain(&self.builtin).chain(drafts);
        all.map(|x| x.name.clone()).collect()
    }
    fn part(&self) -> Part {
        self.drafts
            .last()
            .map(|d| d.part.clone())
            .unwrap_or_default()
    }
    fn edit(&mut self, p: &Project, new: Part) {
        let names = self.names(p);
        if let Some(d) = self.drafts.last_mut() {
            d.edit(new, &names);
        }
    }
    fn problems(&self, p: &Project) -> Vec<Finding> {
        let Some(d) = self.drafts.last().filter(|d| !d.builtin || d.dirty()) else {
            return Vec::new();
        };
        let id = d.id.filter(|id| p.parts.contains_key(id));
        let mut others: Vec<&str> = p
            .parts
            .iter()
            .filter(|(k, _)| Some(**k) != id)
            .map(|(_, x)| x.name.as_str())
            .collect();
        // A project part may keep the name of the built-in part it was placed from.
        if id.is_none() || d.part.name != d.base.name {
            others.extend(self.builtin.iter().map(|x| x.name.as_str()));
        }
        let mut out = draft::check(&d.part, &others);
        if id.is_some_and(|id| p.parts.get(&id) != Some(&d.base)) {
            out.push(draft::finding(
                Severity::Warning,
                "part.changed",
                "The part changed in the project while you edited it; saving replaces that change"
                    .into(),
            ));
        }
        out
    }
}
fn list(problems: &[Finding]) -> String {
    let lines: Vec<_> = problems.iter().map(|f| f.message.as_str()).collect();
    lines.join("\n")
}
fn save_params(d: &Draft, p: &Project) -> Value {
    match d.id.filter(|id| p.parts.contains_key(id)) {
        Some(id) => json!({"id": id, "part": d.part}),
        None => json!({"part": d.part}),
    }
}
fn save(s: &mut AppState) {
    let p = s.session.project().clone();
    let Some(d) = s.library.drafts.last() else {
        return;
    };
    if d.builtin && !d.dirty() {
        s.notice = Some("Built-in parts are read-only. Duplicate the part to change it.".into());
        return;
    }
    if d.id.is_some() && !d.dirty() {
        s.notice = Some("There are no changes to save.".into());
        return;
    }
    let mut problems = s.library.problems(&p);
    if problems.iter().any(|f| f.severity == Severity::Error) {
        problems.retain(|f| f.severity == Severity::Error);
        s.notice = Some(format!("The part was not saved:\n{}", list(&problems)));
        return;
    }
    let (params, old, name) = (save_params(d, &p), d.id, d.part.name.clone());
    let Some(v) = s.run("library.part_save", params) else {
        return;
    };
    let id = v["id"]
        .as_str()
        .and_then(|x| PartId::try_from(x.to_string()).ok())
        .or(old);
    let now = s.session.project().clone();
    let Some((id, part)) = id.and_then(|id| Some((id, now.parts.get(&id)?))) else {
        s.notice = Some("The saved part was not found in the project; the draft is kept.".into());
        return;
    };
    if let Some(d) = s.library.drafts.last_mut() {
        *d = Draft::open(id, part);
    }
    s.notice = Some(format!("Saved: {name}\n{}", list(&problems)).trim().into());
}
fn import(s: &mut AppState, path: &str) {
    if path.trim().is_empty() {
        s.notice = Some("Type the path of a .kicad_sym or .kicad_mod file.".into());
        return;
    }
    let Some(v) = s.run("library.import_kicad", json!({"path": path.trim()})) else {
        return;
    };
    let parts = v["parts"].as_array().map(Vec::as_slice).unwrap_or_default();
    s.notice = Some(format!("Imported parts: {}", parts.len()));
    s.library.import = None;
    let first = parts.first().and_then(|x| x["id"].as_str());
    if let Some(id) = first.and_then(|x| PartId::try_from(x.to_string()).ok()) {
        let p = s.session.project().clone();
        s.library.pick_id(&p, id);
    }
}

pub fn tabs(s: &AppState) -> Vec<Tab> {
    let l = &s.library;
    let button = |id: &str, label: &str, icon: &str, enabled, active| Button {
        id: id.into(),
        label: label.into(),
        icon: icon.into(),
        enabled,
        active,
    };
    let section = |title: &str, buttons| Section {
        title: title.into(),
        buttons,
    };
    let d = l.drafts.last();
    let tool = |id, label, icon, t| button(id, label, icon, true, l.tool == t);
    let undo = d.is_some_and(|d| !d.undo.is_empty());
    let redo = d.is_some_and(|d| !d.redo.is_empty());
    let import = l.import.is_some();
    vec![Tab {
        title: "Part".into(),
        sections: vec![
            section(
                "Part",
                vec![
                    button("part.new", "New part", "new", true, false),
                    button("part.duplicate", "Duplicate", "layer", true, false),
                    button("part.import", "Import KiCad", "folder", true, import),
                    button("part.save", "Save", "save", true, false),
                ],
            ),
            section(
                "Draw",
                vec![
                    tool("tool.select", "Select", "select", Tool::Select),
                    button("part.pin", "Add pin", "part", true, false),
                    button("part.pad", "Add pad", "footprint", true, false),
                    tool("tool.rect", "Rectangle", "outline", Tool::Rect),
                    tool("tool.line", "Line", "track", Tool::Line),
                ],
            ),
            section(
                "Edit",
                vec![
                    button("edit.undo", "Undo", "undo", undo, false),
                    button("edit.redo", "Redo", "redo", redo, false),
                    button("part.delete", "Delete", "delete", l.sel.is_some(), false),
                ],
            ),
        ],
    }]
}

/// Parts with changes that are not in the project yet, on every open or parked draft.
pub fn unsaved(s: &AppState) -> Vec<Part> {
    let drafts = s.library.drafts.iter().filter(|d| d.dirty());
    drafts.map(|d| d.part.clone()).collect()
}
/// Does the draft on screen have changes to save?
pub fn draft_dirty(s: &AppState) -> bool {
    s.library.drafts.last().is_some_and(Draft::dirty)
}
/// (can undo, can redo) of the draft on screen; `None` if it was never changed.
pub fn history(s: &AppState) -> Option<(bool, bool)> {
    let d = s.library.drafts.last()?;
    let steps = (!d.undo.is_empty(), !d.redo.is_empty());
    (d.dirty() || steps.0 || steps.1).then_some(steps)
}

/// Handles a ribbon button at the end of the next `show`. true = handled.
pub fn action(s: &mut AppState, id: &str) -> bool {
    let known = ["part.", "tool.", "edit.undo", "edit.redo"]
        .iter()
        .any(|x| id.starts_with(x));
    if known {
        s.library.queued = Some(id.into());
    }
    known
}
fn apply(s: &mut AppState, id: &str) {
    let p = s.session.project().clone();
    s.library.sync(&p);
    let l = &mut s.library;
    match id {
        "part.new" => {
            let mut d = Draft::blank();
            d.part.name = draft::free_name(&d.part.name, &l.names(&p));
            d.base = d.part.clone();
            l.pick(d);
        }
        "part.duplicate" => {
            let mut d = Draft {
                part: l.part(),
                ..Default::default()
            };
            d.part.name = draft::free_name(&format!("{} copy", d.part.name), &l.names(&p));
            l.pick(d);
        }
        "part.import" => {
            l.import = match l.import {
                Some(_) => None,
                None => Some(String::new()),
            }
        }
        "part.save" => save(s),
        "tool.select" => l.tool = Tool::Select,
        "tool.rect" => l.tool = Tool::Rect,
        "tool.line" => l.tool = Tool::Line,
        "part.pin" | "part.pad" => {
            let mut part = l.part();
            let sel = if id == "part.pin" {
                draft::add_pin(&mut part)
            } else {
                draft::add_pad(&mut part)
            };
            l.edit(&p, part);
            l.sel = Some(sel);
        }
        "part.delete" => {
            let mut part = l.part();
            if let Some(sel) = l.sel.take() {
                draft::delete(&mut part, sel);
                l.edit(&p, part);
            }
        }
        "edit.undo" | "edit.redo" => {
            l.sel = None;
            if let Some(d) = l.drafts.last_mut() {
                d.step(id == "edit.undo");
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    fn state() -> AppState {
        AppState::new(cc_engine::Session::new(samples::divider()))
    }
    fn builtin(s: &mut AppState, name: &str) {
        let p = s.session.project().clone();
        s.library.sync(&p);
        let part = s.library.builtin.iter().find(|x| x.name == name).unwrap();
        let d = Draft::builtin(part);
        s.library.pick(d);
    }
    fn open(s: &AppState) -> &Draft {
        s.library.drafts.last().unwrap()
    }
    #[test]
    fn unsaved_drafts_survive_picking_another_part() {
        let mut s = state();
        let p = s.session.project().clone();
        let id = samples::part_id("R");
        s.library.pick_id(&p, id);
        apply(&mut s, "part.pin");
        let edited = open(&s).part.clone();
        assert_eq!(edited.pins.len(), 3);
        apply(&mut s, "part.new");
        s.library.pick_id(&p, samples::part_id("V"));
        assert_eq!(s.library.drafts.len(), 2, "the untouched new part is gone");
        s.library.pick_id(&p, id);
        assert_eq!(open(&s).part, edited);
        apply(&mut s, "edit.undo");
        assert!(!open(&s).dirty());
        apply(&mut s, "edit.redo");
        assert_eq!(open(&s).part, edited);
        assert_eq!(s.session.project().parts[&id].pins.len(), 2);
    }
    #[test]
    fn builtin_edit_makes_a_copy() {
        let mut s = state();
        builtin(&mut s, "OPAMP");
        apply(&mut s, "part.save");
        assert!(s.notice.take().unwrap().contains("read-only"));
        assert!(s.library.problems(s.session.project()).is_empty());
        apply(&mut s, "part.pin");
        assert_eq!(open(&s).part.name, "OPAMP copy");
        let v = save_params(open(&s), s.session.project());
        assert!(v.get("id").is_none());
        assert_eq!(v["part"]["pins"].as_array().unwrap().len(), 6);
        assert_eq!(
            serde_json::from_value::<Part>(v["part"].clone()).unwrap(),
            open(&s).part
        );
    }
    #[test]
    fn save_refuses_errors_and_sends_the_project_id() {
        let mut s = state();
        let p = s.session.project().clone();
        let id = samples::part_id("R");
        s.library.pick_id(&p, id);
        let mut part = s.library.part();
        part.name = "V".into();
        part.pins[1].number = "1".into();
        s.library.edit(&p, part.clone());
        apply(&mut s, "part.save");
        let text = s.notice.take().unwrap();
        assert!(
            text.contains("not saved") && text.contains("Pin number 1"),
            "{text}"
        );
        assert!(text.contains("\"V\""), "{text}");
        assert!(Arc::ptr_eq(&p, s.session.project()));
        part.name = "R".into();
        part.pins[1].number = "2".into();
        part.pins[1].name = "end".into();
        s.library.edit(&p, part);
        assert!(s.library.problems(&p).is_empty());
        assert_eq!(save_params(open(&s), &p)["id"], json!(id));
    }
    #[test]
    fn saved_part_reaches_the_project() {
        if cc_engine::effect("library.part_save", &json!({})).is_none() {
            return; // the engine does not have the command yet
        }
        let mut s = state();
        builtin(&mut s, "R");
        apply(&mut s, "part.pin");
        apply(&mut s, "part.delete");
        apply(&mut s, "part.save");
        assert!(!open(&s).dirty(), "{:?}", s.notice);
        let id = open(&s).id.unwrap();
        assert_eq!(s.session.project().parts[&id].name, "R copy");
        apply(&mut s, "part.pad");
        apply(&mut s, "part.save");
        assert_eq!(open(&s).id, Some(id), "{:?}", s.notice);
        let pads = &s.session.project().parts[&id]
            .footprint
            .as_ref()
            .unwrap()
            .pads;
        assert_eq!(pads.len(), 3);
    }
    #[test]
    fn import_opens_the_first_part() {
        let mut s = state();
        let path = std::env::temp_dir().join(format!("cc-lib-{}.kicad_mod", std::process::id()));
        let text = r#"(footprint "TP1" (layer "F.Cu") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")))"#;
        std::fs::write(&path, text).unwrap();
        apply(&mut s, "part.import");
        import(&mut s, &path.to_string_lossy());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(open(&s).part.name, "TP1", "{:?}", s.notice);
        assert!(s.library.import.is_none());
    }
}
