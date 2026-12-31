//! The part editor. It works on drafts: the project changes only through `library.part_save`.
mod canvas;
mod draft;
mod own;
mod paste;
mod props;
mod spice;
mod table;
mod view;
pub use own::{Step, Thing, again, offer};
pub use view::show;

use crate::parts_panel::{self, Chooser, Latest, PartsPanel};
use crate::state::AppState;
use cc_canvas::{board, schematic};
use cc_library::wizard;
use cc_model::*;
use cc_ui::shell::{Button, Section, Tab};
pub use draft::Draft;
use draft::{Array, Order, Sel};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Tool {
    #[default]
    Select,
    Line,
    Rect,
    Circle,
    Arc,
    Text,
}
/// What the middle shows; the tabs of the status bar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Pane {
    #[default]
    Both,
    Solid,
    Symbol,
    Footprint,
    Pins,
    Pads,
}
const PANES: [(Pane, &str); 6] = [
    (Pane::Both, "Symbol and footprint"),
    (Pane::Solid, "With 3D body"),
    (Pane::Symbol, "Symbol"),
    (Pane::Footprint, "Footprint"),
    (Pane::Pins, "Pin table"),
    (Pane::Pads, "Pad table"),
];
/// A form with steps; it takes the place of the properties.
#[derive(Clone, Debug, Default, PartialEq)]
enum Panel {
    #[default]
    Properties,
    /// The path of a KiCad file.
    Import(String),
    Array(Array),
    Wizard(wizard::Wizard),
    /// The path of a SPICE file and the models found in it.
    Models(String, Vec<(String, String)>),
    /// The user's own libraries.
    Own,
}
/// A click in the left dock. It waits until the fields on the right have committed their text.
enum Pick {
    Row(String),
    Part(Box<parts_panel::Loaded>),
}
#[derive(Default)]
pub struct Library {
    /// The last one is open; the others are kept because they have unsaved changes.
    drafts: Vec<Draft>,
    /// The unit on screen, from 1; 0 is a part in one piece, or what all units share.
    unit: u8,
    sel: Option<Sel>,
    tool: Tool,
    query: String,
    panel: Panel,
    pane: Pane,
    /// The left dock shows the installed parts, not the project's.
    installed: bool,
    /// The left dock lists the check results.
    findings: bool,
    browser: PartsPanel,
    /// The installed part being read, after a click in the browser.
    opening: Latest<Result<parts_panel::Loaded, String>>,
    /// Its row, so the same click does not read it twice.
    asked: Option<String>,
    chooser: Chooser,
    /// Footprints that fit the installed part on screen.
    fits: Vec<String>,
    /// The footprint being read for the part on screen.
    footprint_file: Latest<Result<Footprint, String>>,
    /// The layer the drawing tools use in the footprint.
    layer: Option<LayerId>,
    /// The item being dragged and where it was grabbed.
    drag: Option<(Sel, Pt)>,
    /// The drawing in progress: in the footprint?, its first point, and the end of an arc.
    corner: Option<(bool, Pt, Option<Pt>)>,
    /// The table cell that gets the keyboard next: row and column.
    cell: Option<(usize, usize)>,
    pick: Option<Pick>,
    /// The clipboard was asked for a table of pins, which counts until this time.
    pasting: f64,
    /// A ribbon click waits here until the form has committed the text field that loses focus.
    queued: Option<String>,
    own: own::Form,
    /// The name typed for a new field of the part.
    new_field: String,
    symbol: schematic::State,
    footprint: board::State,
    body: parts_panel::Body,
}
impl Library {
    /// Chooses one of the user's libraries as the list in the form does.
    #[cfg(test)]
    pub fn choose_library(&mut self, name: &str) -> bool {
        self.own.choose(name)
    }
    /// Follows the project: drafts without changes are read again, and one is always open.
    fn sync(&mut self, p: &Project) {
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
        self.keep_unit();
        if self.drafts.is_empty() {
            let first = p.parts.iter().next();
            self.open(first.map_or_else(Draft::blank, |(id, x)| Draft::open(*id, x)));
        }
    }
    fn open(&mut self, d: Draft) {
        self.drafts.retain(Draft::dirty);
        self.unit = d.part.unit_count().min(1);
        self.drafts.push(d);
        self.sel = None;
        self.drag = None;
        self.corner = None;
        self.cell = None;
        self.fits.clear();
        self.footprint_file = Latest::default();
        if matches!(
            self.panel,
            Panel::Wizard(_) | Panel::Array(_) | Panel::Models(..)
        ) {
            self.panel = Panel::Properties;
        }
        self.symbol.fitted = false;
        self.footprint.fitted = false;
    }
    /// Opens a project part, or goes back to its unsaved draft.
    fn pick_id(&mut self, p: &Project, id: PartId) {
        if let Some(i) = self.drafts.iter().position(|d| d.id == Some(id)) {
            let d = self.drafts.remove(i);
            self.open(d);
        } else if let Some(x) = p.parts.get(&id) {
            self.open(Draft::open(id, x));
        }
    }
    fn names(&self, p: &Project) -> Vec<String> {
        let others = self.drafts.len().saturating_sub(1);
        let drafts = self.drafts.iter().take(others).map(|d| &d.part);
        let all = p.parts.values().chain(parts_panel::builtin()).chain(drafts);
        all.map(|x| x.name.clone()).collect()
    }
    /// An undo may take the unit on screen away.
    fn keep_unit(&mut self) {
        let n = self.drafts.last().map_or(0, |d| d.part.unit_count());
        self.unit = self.unit.min(n);
    }
    /// The part to edit: its `drawings` are those of the unit on screen. `edit` takes it back.
    fn part(&self) -> Part {
        let part = self.drafts.last().map(|d| d.part.clone());
        let mut part = part.unwrap_or_default();
        draft::swap_unit(&mut part, self.unit);
        part
    }
    /// What the symbol view shows of an edited part: one unit, or what all units share.
    fn shown(&self, mut part: Part) -> Part {
        draft::swap_unit(&mut part, self.unit);
        if self.unit > 0 {
            return part.shown(self.unit).into_owned();
        }
        if !part.units.is_empty() {
            part.pins.retain(|x| x.unit == 0);
            part.units.clear();
        }
        part
    }
    fn edit(&mut self, p: &Project, mut new: Part) {
        draft::swap_unit(&mut new, self.unit);
        if self.drafts.last().is_none_or(|d| d.part == new) {
            return;
        }
        // The whole symbol keeps its units apart, whatever one of them has become.
        new.arrange_units();
        self.set(p, new);
    }
    fn set(&mut self, p: &Project, new: Part) {
        if self.drafts.last().is_none_or(|d| d.part == new) {
            return;
        }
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
            others.extend(parts_panel::builtin().iter().map(|x| x.name.as_str()));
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
        s.warn("Library parts are read-only. Change the part or add it to the project first.");
        s.action = Some(("Add to project", "part.add"));
        return;
    }
    if d.id.is_some() && !d.dirty() {
        s.notice = Some("There are no changes to save.".into());
        return;
    }
    let mut problems = s.library.problems(&p);
    if problems.iter().any(|f| f.severity == Severity::Error) {
        problems.retain(|f| f.severity == Severity::Error);
        s.warn(format!("The part was not saved:\n{}", list(&problems)));
        if !s.library.findings {
            s.action = Some(("Show the checks", "part.checks"));
        }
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
        s.fail("The saved part was not found in the project; the draft is kept.");
        return;
    };
    if let Some(d) = s.library.drafts.last_mut() {
        *d = Draft::open(id, part);
    }
    if problems.is_empty() {
        s.good(format!("Saved: {name}"));
    } else {
        s.warn(format!("Saved: {name}\n{}", list(&problems)));
    }
}
fn import(s: &mut AppState, path: &str) {
    if path.trim().is_empty() {
        s.warn("Type the path of a .kicad_sym or .kicad_mod file.");
        return;
    }
    let Some(v) = s.run("library.import_kicad", json!({"path": path.trim()})) else {
        return;
    };
    let parts = v["parts"].as_array().map(Vec::as_slice).unwrap_or_default();
    s.good(format!("Imported parts: {}", parts.len()));
    s.library.panel = Panel::Properties;
    let first = parts.first().and_then(|x| x["id"].as_str());
    if let Some(id) = first.and_then(|x| PartId::try_from(x.to_string()).ok()) {
        let p = s.session.project().clone();
        s.library.pick_id(&p, id);
    }
}

/// Puts an unchanged library part into the project, or opens the project's copy of it.
fn add(s: &mut AppState) {
    let p = s.session.project().clone();
    let Some(d) = s.library.drafts.last().filter(|d| d.builtin && !d.dirty()) else {
        save(s);
        return;
    };
    let name = d.part.name.clone();
    let known = p
        .parts
        .iter()
        .find(|(_, x)| x.name == name)
        .map(|(id, _)| *id);
    let part = json!({"part": d.part});
    let id = known.or_else(|| {
        let v = s.run("library.part_save", part)?;
        PartId::try_from(v["id"].as_str()?.to_string()).ok()
    });
    let Some(id) = id else { return };
    let p = s.session.project().clone();
    s.library.pick_id(&p, id);
    s.library.installed = false;
    match known {
        Some(_) => s.notice = Some(format!("{name} is already in the project.")),
        None => s.good(format!("Added to the project: {name}")),
    }
}
/// Hands the part to the schematic, where it hangs at the pointer. Changes are saved first.
fn place(s: &mut AppState) {
    if s.library
        .drafts
        .last()
        .is_some_and(|d| d.id.is_none() || d.dirty())
    {
        add(s);
    }
    let open = s.library.drafts.last().filter(|d| !d.dirty());
    let Some(id) = open.and_then(|d| d.id) else {
        return;
    };
    // "Saved" or "already in the project" says nothing new here.
    (s.notice, s.tone, s.action) = (None, None, None);
    crate::schematic::action(s, &format!("place:{}", String::from(id)));
    s.go = Some(crate::state::Workspace::Schematic);
}
/// Reads the models of a SPICE file.
fn read_models(s: &mut AppState, path: &str) {
    let path = path.trim().to_string();
    if path.is_empty() {
        s.warn("Type the path of a SPICE file, such as .lib, .mod or .cir.");
        return;
    }
    let Some(v) = s.run("library.spice_models", json!({"path": path})) else {
        return;
    };
    let text = |x: &Value| x.as_str().unwrap_or_default().to_string();
    let models: Vec<_> = v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| (text(&m["name"]), text(&m["kind"])))
        .collect();
    if models.is_empty() {
        s.warn("The file has no .model and no .subckt.");
    }
    s.library.panel = Panel::Models(path, models);
}
/// Copies one model of the file into the draft.
fn attach(s: &mut AppState, path: &str, name: &str) {
    let size = std::fs::metadata(path).map(|m| m.len());
    let text = match size {
        Ok(n) if n > spice::MAX_FILE => Err("The file is too large for a model file.".into()),
        Ok(_) => std::fs::read(path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    let mut part = s.library.part();
    match text.and_then(|t| spice::model(&t, name, &part)) {
        Ok(m) => {
            part.spice = Some(m);
            let p = s.session.project().clone();
            s.library.edit(&p, part);
            s.library.panel = Panel::Properties;
            s.library.sel = None;
            s.good(format!(
                "Attached {name}. Check that the nodes name the right pins."
            ));
        }
        Err(e) => s.fail(e),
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
    let tool = |id, label, icon, t| button(id, label, icon, true, l.tool == t);
    let form = |id, label, icon, on| button(id, label, icon, true, on);
    let array = |pads| matches!(&l.panel, Panel::Array(a) if a.pads == pads);
    let import = matches!(l.panel, Panel::Import(_));
    let wizard = matches!(l.panel, Panel::Wizard(_));
    let turns = matches!(l.sel, Some(Sel::Pin(_) | Sel::Pad(_)));
    vec![Tab {
        title: "Part".into(),
        sections: vec![
            section(
                "Part",
                vec![
                    button("part.new", "New part", "new", true, false),
                    button("part.duplicate", "Duplicate", "duplicate", true, false),
                    form("part.import", "Import KiCad file", "import", import),
                    button("part.save", "Save", "save", true, false),
                    form(
                        "part.libraries",
                        "My libraries",
                        "library",
                        l.panel == Panel::Own,
                    ),
                    button(
                        "part.place",
                        "Place in the schematic",
                        "schematic",
                        true,
                        false,
                    ),
                ],
            ),
            section(
                "Pins and pads",
                vec![
                    button("part.pin", "Add pin", "pin", true, false),
                    form("part.pins", "Add several pins", "ic", array(false)),
                    button("part.pad", "Add pad", "pad", true, false),
                    form("part.pads", "Add several pads", "grid", array(true)),
                    form("part.wizard", "Footprint wizard", "footprint", wizard),
                ],
            ),
            section(
                "Draw",
                vec![
                    tool("tool.select", "Select", "select", Tool::Select),
                    tool("tool.line", "Line", "line", Tool::Line),
                    tool("tool.rect", "Rectangle", "rectangle", Tool::Rect),
                    tool("tool.circle", "Circle", "circle", Tool::Circle),
                    tool("tool.arc", "Arc", "arc", Tool::Arc),
                    tool("tool.text", "Text", "text", Tool::Text),
                    button(
                        "part.courtyard",
                        "Courtyard around the pads",
                        "outline",
                        true,
                        false,
                    ),
                ],
            ),
            section(
                "Edit",
                vec![
                    button("part.rotate", "Rotate", "rotate", turns, false),
                    button("part.delete", "Delete", "delete", l.sel.is_some(), false),
                ],
            ),
        ],
    }]
}

/// Parts with changes that are not in the project yet, on every open or parked draft.
pub fn unsaved(s: &AppState) -> Vec<Part> {
    unsaved_drafts(s).map(|d| d.part.clone()).collect()
}
/// The unsaved drafts without their undo steps, as a safety copy keeps them.
pub fn drafts(s: &AppState) -> Vec<Draft> {
    let copy = |d: &Draft| Draft {
        id: d.id,
        builtin: d.builtin,
        base: d.base.clone(),
        part: d.part.clone(),
        ..Default::default()
    };
    unsaved_drafts(s).map(copy).collect()
}
fn unsaved_drafts(s: &AppState) -> impl Iterator<Item = &Draft> {
    s.library.drafts.iter().filter(|d| d.dirty())
}
/// Are these the unsaved drafts?
pub fn same_drafts(s: &AppState, kept: &[Draft]) -> bool {
    let same = |a: &Draft, b: &Draft| (a.id, &a.part, &a.base) == (b.id, &b.part, &b.base);
    let mut now = unsaved_drafts(s);
    kept.iter().all(|k| now.next().is_some_and(|d| same(d, k))) && now.next().is_none()
}
/// Forgets the unsaved drafts and returns them, for `restore`.
pub fn take_drafts(s: &mut AppState) -> Vec<Draft> {
    let all = s.library.drafts.extract_if(.., |d| d.dirty());
    all.collect()
}
/// Opens drafts again that were kept elsewhere; the last one is on screen.
pub fn restore(s: &mut AppState, drafts: Vec<Draft>) {
    drafts.into_iter().for_each(|d| s.library.open(d));
}
/// Saves every draft in the project. `false`: one of them has a mistake; it is on screen and the notice says why.
pub fn save_all(s: &mut AppState) -> bool {
    while let Some(i) = s.library.drafts.iter().position(Draft::dirty) {
        let d = s.library.drafts.remove(i);
        s.library.open(d);
        save(s);
        if draft_dirty(s) {
            s.go = Some(crate::state::Workspace::Library);
            return false;
        }
    }
    true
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
    if id == "library.again" {
        again(s);
        return true;
    }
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
            l.open(d);
        }
        "part.duplicate" => {
            let mut d = Draft {
                part: l.drafts.last().map(|d| d.part.clone()).unwrap_or_default(),
                ..Default::default()
            };
            d.part.name = draft::free_name(&format!("{} copy", d.part.name), &l.names(&p));
            l.open(d);
        }
        "part.import" => {
            l.panel = match l.panel {
                Panel::Import(_) => Panel::Properties,
                _ => Panel::Import(String::new()),
            }
        }
        "part.libraries" => {
            l.panel = match l.panel {
                Panel::Own => Panel::Properties,
                _ => Panel::Own,
            };
        }
        "part.wizard" => {
            l.panel = match l.panel {
                Panel::Wizard(_) => Panel::Properties,
                _ => Panel::Wizard(Default::default()),
            };
            if matches!(l.pane, Pane::Symbol | Pane::Pins) {
                l.pane = Pane::Footprint;
            }
        }
        "part.pins" | "part.pads" => {
            let pads = id == "part.pads";
            l.panel = match &l.panel {
                Panel::Array(a) if a.pads == pads => Panel::Properties,
                _ => Panel::Array(Array {
                    pads,
                    columns: if pads { 2 } else { 1 },
                    rows: 4,
                    pitch: if pads {
                        Pt::mm(5.0, 1.27)
                    } else {
                        Pt::new(8 * draft::GRID, 2 * draft::GRID)
                    },
                    center: if pads {
                        Pt::default()
                    } else {
                        Pt::new(-4 * draft::GRID, 0)
                    },
                    first: draft::next_number(&l.part(), pads),
                    order: if pads { Order::Around } else { Order::Columns },
                }),
            };
        }
        "part.courtyard" => {
            let mut part = l.part();
            let f = part.footprint.as_mut();
            if f.is_some_and(|f| draft::courtyard(f, Nm::mm(0.25))) {
                l.edit(&p, part);
                l.sel = None;
            } else {
                s.warn("The footprint has no pads yet.");
                s.action = Some(("Add pad", "part.pad"));
            }
        }
        "part.rotate" => {
            let mut part = l.part();
            if let Some(sel) = l.sel {
                draft::rotate(&mut part, sel);
                l.edit(&p, part);
            }
        }
        "part.checks" => l.findings = true,
        "part.add" => add(s),
        "part.save" => save(s),
        "part.place" => place(s),
        _ if id.starts_with("tool.") => {
            l.corner = None;
            l.tool = match id {
                "tool.line" => Tool::Line,
                "tool.rect" => Tool::Rect,
                "tool.circle" => Tool::Circle,
                "tool.arc" => Tool::Arc,
                "tool.text" => Tool::Text,
                _ => Tool::Select,
            };
            if l.tool != Tool::Select {
                l.sel = None;
                l.panel = Panel::Properties;
            }
        }
        "part.pin" | "part.pad" => {
            let mut part = l.part();
            let sel = if id == "part.pin" {
                draft::add_pin(&mut part, l.unit)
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
        "part.unit_add" | "part.unit_remove" => {
            let mut part = l.drafts.last().map(|d| d.part.clone()).unwrap_or_default();
            if id == "part.unit_add" {
                if part.units.len() >= 255 {
                    s.warn("A part has at most 255 units.");
                    return;
                }
                draft::add_unit(&mut part);
            } else {
                draft::remove_unit(&mut part, l.unit);
            }
            part.arrange_units();
            let last = part.unit_count();
            l.set(&p, part);
            l.unit = if id == "part.unit_add" {
                last
            } else {
                l.unit.min(last)
            };
            l.sel = None;
            l.symbol.fitted = false;
        }
        "edit.undo" | "edit.redo" => {
            l.sel = None;
            l.corner = None;
            if let Some(d) = l.drafts.last_mut() {
                d.step(id == "edit.undo");
            }
            l.keep_unit();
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
        let part = parts_panel::builtin()
            .iter()
            .find(|x| x.name == name)
            .unwrap();
        let d = Draft::builtin(part);
        s.library.open(d);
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
    fn library_parts_are_added_once() {
        let mut s = state();
        builtin(&mut s, "OPAMP");
        apply(&mut s, "part.add");
        let id = open(&s).id.expect("a project part is open");
        assert_eq!(s.session.project().parts[&id].name, "OPAMP");
        let parts = s.session.project().parts.len();
        builtin(&mut s, "OPAMP");
        apply(&mut s, "part.add");
        assert_eq!(
            (open(&s).id, s.session.project().parts.len()),
            (Some(id), parts)
        );
    }
    #[test]
    fn a_changed_installed_part_keeps_its_free_name() {
        let mut s = state();
        let p = s.session.project().clone();
        let part = Part {
            name: "LM358".into(),
            prefix: "U".into(),
            ..Default::default()
        };
        s.library.open(Draft::builtin(&part));
        apply(&mut s, "part.pin");
        assert_eq!(open(&s).part.name, "LM358");
        assert!(open(&s).dirty() && s.library.problems(&p).is_empty());
        apply(&mut s, "part.save");
        assert!(
            s.session
                .project()
                .parts
                .values()
                .any(|x| x.name == "LM358")
        );
    }
    #[test]
    fn a_model_from_a_file_goes_into_the_draft() {
        let mut s = state();
        builtin(&mut s, "2N3904");
        let path = std::env::temp_dir().join(format!("cc-model-{}.lib", std::process::id()));
        std::fs::write(&path, ".model BC547 NPN(IS=1f\n+ BF=300)\n").unwrap();
        read_models(&mut s, &path.to_string_lossy());
        let found = vec![("BC547".to_string(), "NPN".to_string())];
        assert!(matches!(&s.library.panel, Panel::Models(_, x) if *x == found));
        attach(&mut s, &path.to_string_lossy(), "BC547");
        std::fs::remove_file(&path).unwrap();
        let m = open(&s).part.spice.clone().unwrap();
        assert_eq!(m.card.as_deref(), Some(".model BC547 NPN(IS=1f\n+ BF=300)"));
        assert_eq!((m.element, m.nodes.len()), ('Q', 3));
        attach(&mut s, &path.to_string_lossy(), "BC547");
        assert!(s.notice.is_some());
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
        assert_eq!(s.library.panel, Panel::Properties);
    }
}
