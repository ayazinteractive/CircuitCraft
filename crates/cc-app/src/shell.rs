mod examples;
mod guide;
mod more;
mod palette;
mod preferences;
mod start;

use crate::keep::{self, Copy, Crashed, Keep};
use crate::prefs::{self, APP_ACTIONS, Store};
use crate::state::{AppState, Workspace};
use crate::{board3d, chat, library, pcb, schematic, simulate};
use cc_look::Tokens;
use cc_look::text::t;
use cc_ui::shell::{Hit, Tab, Tone, TopBar};
use cc_ui::{dock, forms};
use eframe::icon_data::IconDataExt as _;
use egui::{Frame, Panel};
use serde_json::json;
use std::path::PathBuf;

const WORKSPACES: [&str; 5] = ["Schematic", "PCB", "Simulate", "3D", "Library"];
const LIBRARY: usize = 4;
/// Width of the assistant.
const CHAT: f32 = 360.0;
/// The menu at the right of the top bar.
const MENU: [&str; 10] = [
    "app.save_as",
    "app.save_copy",
    "app.revert",
    "app.earlier",
    "app.messages",
    "app.shortcuts",
    "app.theme_system",
    "app.tour",
    "app.news",
    "app.about",
];
/// Notices that can be read again.
const MESSAGES: usize = 200;
/// These need parameters, but the shell fills them in or asks for them.
const HANDLED: [&str; 2] = ["project.save", "project.open"];

/// What lies over the workspace.
#[derive(Clone, Debug, PartialEq)]
enum Window {
    /// The start page: recent projects and whether each folder still exists.
    Start(Vec<(String, bool)>),
    Open {
        path: String,
        found: Vec<String>,
    },
    Preferences(preferences::Page),
    /// Copies of the board for the assembly house.
    Panel(Box<crate::panel::Form>),
    /// What an import left out or changed.
    Notes(Vec<String>),
    /// Why the autorouter left connections open.
    Unrouted(Vec<String>),
    /// The project has changes that would be lost.
    Unsaved(Next),
    /// Work that a crash left behind; the first of `App::crashed`.
    Recover,
    Revert,
    Earlier(Vec<Copy>),
    Messages,
    Shortcuts,
    /// The lines about new versions, and whether the start page comes after them.
    News(Vec<String>, bool),
    /// The filter of the list of crates.
    About(String),
}
/// What to do after the question about unsaved changes.
#[derive(Clone, Debug, PartialEq)]
enum Next {
    /// `project.new` or `project.sample`
    Command(String),
    Open(String),
    /// The number of an example.
    Example(usize),
    Earlier(Copy),
    Tour,
    Close,
}

#[derive(Clone, Debug, PartialEq)]
enum Later {
    Command(String),
    /// A button of the workspace.
    Action(String),
}
struct App {
    s: AppState,
    workspace: usize,
    tab: usize,
    palette: Option<palette::Palette>,
    window: Option<Window>,
    store: Store,
    toast: Option<Toast>,
    /// Asked for while a text field had the keyboard: it runs when the field has committed its text.
    later: Option<Later>,
    /// The right dock makes room for the assistant.
    yields: bool,
    /// The user wants the right dock although the canvas is narrow.
    keep_right: bool,
    screenshot: Option<PathBuf>,
    frames: u32,
    keep: Keep,
    crashed: Vec<Crashed>,
    /// Every notice so far, the newest last: when, what kind and the text.
    messages: Vec<(u64, Tone, String)>,
    tools: more::Tools,
    /// The step of the tour on screen.
    tour: Option<usize>,
    /// Size of the text in percent and whether things move, as last applied.
    comfort: (u32, bool),
    /// The system asks for less motion.
    still: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The keyboard moved the focus last, so the focus has to be seen.
    tabbing: bool,
    /// The theme of the last frame; another one now is a choice of the user.
    light: bool,
    /// Left, top, width and height of the window and since when it is there.
    rests: ([f32; 4], f64),
}

/// The visible notice, the button on it and the time it closes.
#[derive(Debug)]
struct Toast {
    tone: Tone,
    text: String,
    action: Option<(&'static str, &'static str)>,
    until: f64,
}

/// Opens the window, with the project in `project` if one is given.
pub fn run(project: Option<PathBuf>) -> Result<(), String> {
    let asked = std::env::var("CIRCUITCRAFT_WORKSPACE");
    let workspace = match asked.as_deref() {
        Ok("pcb") => 1,
        Ok("simulate") => 2,
        Ok("3d") => 3,
        Ok("library") => 4,
        _ => 0,
    };
    let light = std::env::var("CIRCUITCRAFT_THEME")
        .ok()
        .map(|v| v == "light");
    let screenshot = std::env::var_os("CIRCUITCRAFT_SCREENSHOT").map(PathBuf::from);
    // A screenshot run neither reads nor writes the user's preferences.
    let path = prefs::default_path().filter(|_| screenshot.is_none());
    let dir = path.as_ref().and_then(|p| Some(p.parent()?.to_owned()));
    keep::catch_crashes();
    let (store, notice) = Store::open(path);
    let now = store.prefs();
    // Never on this computer, also not with a file that could not be read.
    let fresh = now == Default::default() && notice.is_none();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("CircuitCraft")
        .with_app_id("circuitcraft")
        .with_icon(egui::IconData {
            rgba: cc_look::app_icon::rgba(256),
            width: 256,
            height: 256,
        })
        .with_inner_size(now.size.unwrap_or([1440.0, 900.0]))
        .with_min_inner_size([1280.0, 720.0])
        .with_maximized(now.maximized);
    if let Some(place) = now.place {
        viewport = viewport.with_position(place);
    }
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "CircuitCraft",
        options,
        Box::new(move |cc| {
            let session = cc_engine::Session::new(cc_model::samples::divider());
            let mut app = App::new(AppState::new(session), store);
            app.s.claims = keep::Claims::new(dir.clone());
            app.keep = Keep::new(dir);
            if let Some(text) = notice {
                app.s.warn(text);
            }
            if let Some(light) = light {
                (app.s.prefs.light, app.s.prefs.system_theme) = (light, false);
            }
            app.s.chat.open = std::env::var_os("CIRCUITCRAFT_CHAT").is_some();
            app.workspace = workspace;
            app.screenshot = screenshot;
            app.s.board3d.gpu = cc.wgpu_render_state.clone();
            app.s.picker = Some(crate::pick::native);
            let opened = project.is_some_and(|path| app.open_project(&path));
            app.crashed = app.keep.crashed();
            let start = app.screenshot.is_none() && asked.is_err();
            if (start && !opened) || asked.as_deref() == Ok("start") {
                app.command("app.home");
            }
            if start && app.crashed.is_empty() {
                app.welcome(fresh && !opened);
            }
            if !app.crashed.is_empty() {
                app.window = Some(Window::Recover);
            }
            app.tools.check(&cc.egui_ctx);
            cc_look::fonts::install(&cc.egui_ctx);
            motion(&cc.egui_ctx, 0.12);
            theme(app.s.prefs.light).apply(&cc.egui_ctx);
            app.read_libraries(&cc.egui_ctx);
            let (ctx, still) = (cc.egui_ctx.clone(), app.still.clone());
            std::thread::spawn(move || {
                if reduced_motion() {
                    still.store(true, std::sync::atomic::Ordering::Relaxed);
                    ctx.request_repaint();
                }
            });
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| e.to_string())
}

fn theme(light: bool) -> Tokens {
    if light {
        Tokens::light()
    } else {
        Tokens::dark()
    }
}

/// Seconds that fades and slides take.
fn motion(ctx: &egui::Context, seconds: f32) {
    ctx.all_styles_mut(|s| s.animation_time = seconds);
}
/// Did the user ask the system for less motion? On Windows only the Preferences say so.
fn reduced_motion() -> bool {
    let says = |program: &str, args: [&str; 3], yes: &[u8]| {
        let out = std::process::Command::new(program).args(args).output();
        out.is_ok_and(|o| o.stdout.trim_ascii() == yes)
    };
    if cfg!(target_os = "macos") {
        let key = ["read", "com.apple.universalaccess", "reduceMotion"];
        return says("/usr/bin/defaults", key, b"1");
    }
    let key = ["get", "org.gnome.desktop.interface", "enable-animations"];
    cfg!(target_os = "linux") && says("gsettings", key, b"false")
}

/// The parameters a command cannot run without.
fn required(input: &str) -> Vec<String> {
    let schema = serde_json::from_str::<serde_json::Value>(input).unwrap_or_default();
    let names = schema["required"].as_array().into_iter().flatten();
    names
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// The field being edited commits its text when it loses focus.
fn leave_field(ctx: &egui::Context) {
    ctx.memory_mut(|m| m.focused().into_iter().for_each(|id| m.surrender_focus(id)));
}
/// Can the shell start this action without asking for anything else?
fn runs(id: &str) -> bool {
    HANDLED.contains(&id)
        || APP_ACTIONS.iter().any(|a| a.0 == id)
        || cc_engine::commands()
            .iter()
            .any(|c| c.id == id && required(c.input).is_empty())
}

impl App {
    fn new(mut s: AppState, store: Store) -> Self {
        s.prefs = store.prefs();
        let light = s.prefs.light;
        App {
            s,
            workspace: 0,
            tab: 0,
            palette: None,
            window: None,
            store,
            toast: None,
            later: None,
            yields: false,
            keep_right: false,
            screenshot: None,
            frames: 0,
            keep: Keep::default(),
            crashed: Vec::new(),
            messages: Vec::new(),
            tools: Default::default(),
            tour: None,
            comfort: (100, false),
            still: Default::default(),
            tabbing: false,
            light,
            rests: Default::default(),
        }
    }

    fn read_libraries(&mut self, ctx: &egui::Context) {
        let wake = ctx.clone();
        let own = self.s.prefs.folders.clone();
        self.s.libraries.start(&own, move || wake.request_repaint());
    }

    /// Unsaved changes keep the window open and ask once, about the project and the part drafts together.
    fn guard_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        // Its field always has the keyboard and nothing in it is lost.
        self.palette = None;
        if ctx.text_edit_focused() {
            // The typed text counts as a change, so ask again when it is committed.
            leave_field(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.unsaved() {
            self.window = Some(Window::Unsaved(Next::Close));
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }
    /// Would work be lost with this project, in it or in the part editor?
    fn unsaved(&self) -> bool {
        self.s.dirty() || !library::unsaved(&self.s).is_empty()
    }

    /// Replaces the project or closes, after asking about unsaved changes. `false` if that is not done.
    fn go_on(&mut self, next: Next, ctx: Option<&egui::Context>) -> bool {
        if self.unsaved() {
            self.window = Some(Window::Unsaved(next));
            return false;
        }
        let done = match &next {
            Next::Command(id) => self.s.replace(id, json!({})),
            Next::Open(path) => self.open_project(path.as_ref()),
            Next::Example(n) => self.open_example(*n),
            Next::Tour => self.start_tour(),
            Next::Earlier(copy) => self.bring_back(copy),
            Next::Close => {
                if let Some(ctx) = ctx {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                true
            }
        };
        if done {
            self.window = None;
        }
        done
    }

    /// The path is a project folder, the project file inside it, or a KiCad file.
    fn open_project(&mut self, path: &std::path::Path) -> bool {
        let path = std::path::absolute(path).unwrap_or(path.into());
        let kind = path.extension().and_then(|e| e.to_str());
        if matches!(kind, Some("kicad_pro" | "kicad_sch" | "kicad_pcb")) {
            let q = json!({ "path": path });
            return self.s.replace("project.import_kicad", q);
        }
        let file = path.file_name().is_some_and(|n| n == "project.ccraft");
        let dir = path.parent().filter(|_| file).unwrap_or(&path);
        self.s.replace("project.open", json!({ "path": dir }))
    }

    fn command(&mut self, id: &str) {
        // In the Library these belong to the part draft on screen, if it has changes.
        if self.workspace == LIBRARY {
            let draft = match id {
                "project.save" if library::draft_dirty(&self.s) => Some("part.save"),
                "edit.undo" | "edit.redo" if library::history(&self.s).is_some() => Some(id),
                _ => None,
            };
            if let Some(id) = draft {
                library::action(&mut self.s, id);
                return;
            }
        }
        if id == "edit.undo" && self.workspace == 0 && schematic::step_back(&mut self.s) {
            return;
        }
        match id {
            "project.save" => self.s.save(),
            "library.again" => library::again(&mut self.s),
            "library.show" => self.s.go = Some(crate::state::Workspace::Library),
            // Buttons on notices of the Library.
            _ if id.starts_with("part.") => {
                self.s.go = Some(crate::state::Workspace::Library);
                library::action(&mut self.s, id);
            }
            // The schematic also tells what changed on the board.
            "board.update_from_schematic" if self.workspace == 0 => {
                schematic::action(&mut self.s, id);
            }
            "project.new" | "project.sample" => _ = self.go_on(Next::Command(id.into()), None),
            "app.save_as" => self.s.save_as(),
            "app.save_copy" => self.s.save_copy(),
            "app.revert" if self.s.path.is_none() => {
                self.s
                    .warn("This project was never saved, so there is nothing to go back to.");
                self.s.action = Some(("Save", "project.save"));
            }
            "app.revert" if !self.s.dirty() && !self.s.changed_on_disk() => {
                self.s.notice = Some("There are no changes since the last save.".into());
            }
            "app.revert" => self.window = Some(Window::Revert),
            "app.earlier" => {
                let path = self.s.path.clone();
                let all = path.map(|p| self.keep.history(&p)).unwrap_or_default();
                self.window = Some(Window::Earlier(all));
            }
            "app.messages" => self.window = Some(Window::Messages),
            "app.shortcuts" => self.window = Some(Window::Shortcuts),
            "app.tour" => _ = self.go_on(Next::Tour, None),
            "app.news" => self.window = Some(Window::News(guide::news(""), false)),
            "app.about" => self.window = Some(Window::About(String::new())),
            "app.theme_system" => self.s.prefs.system_theme = true,
            "project.open" if self.s.picker.is_some() => {
                if let Some(path) = self.s.pick(crate::pick::Pick::Project) {
                    self.go_on(Next::Open(path.to_string_lossy().into_owned()), None);
                }
            }
            "project.open" => {
                let found = crate::state::projects_dir()
                    .map(|d| crate::state::projects_in(&d))
                    .unwrap_or_default();
                self.window = Some(Window::Open {
                    path: String::new(),
                    found: found.iter().map(|p| p.display().to_string()).collect(),
                });
            }
            "app.unrouted" => {
                self.window = Some(Window::Unrouted(self.s.unrouted.clone()));
            }
            "app.home" => {
                let recent = self.s.prefs.recent.iter();
                let exists = |p: &String| std::path::Path::new(p).is_dir();
                self.window = Some(Window::Start(
                    recent.map(|p| (p.clone(), exists(p))).collect(),
                ));
            }
            "app.preferences" => self.window = Some(Window::Preferences(Default::default())),
            "panel.set" => crate::panel::ask(),
            "app.search" => self.palette = Some(palette::Palette::new(&self.s, self.workspace)),
            "app.assistant" => {
                self.s.chat.open = !self.s.chat.open;
                self.keep_right = false;
            }
            "app.theme" => self.s.prefs.light = !self.s.prefs.light,
            "app.left_dock" => self.s.prefs.left_dock = !self.s.prefs.left_dock,
            "app.right_dock" if self.yields => self.keep_right = true,
            "app.right_dock" => self.s.prefs.right_dock = !self.s.prefs.right_dock,
            // These run in the background through their workspace.
            "route.auto" | "route.improve" | "route.rip" | "drc.run" => {
                pcb::action(&mut self.s, id);
            }
            "sim.run" => {
                simulate::action(&mut self.s, id);
            }
            _ => {
                let spec = cc_engine::commands().iter().find(|c| c.id == id);
                let missing = spec.map(|c| required(c.input)).unwrap_or_default();
                if missing.is_empty() {
                    self.s.run(id, json!({}));
                } else {
                    self.s.warn(format!(
                        "{} needs parameters: {}. Use its tool in the workspace or ask the assistant.",
                        spec.map_or(id, |c| c.label),
                        missing.join(", ")
                    ));
                }
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.palette.is_some()
            || matches!(&self.window, Some(w) if !matches!(w, Window::Start(_)))
        {
            return;
        }
        let start = self.window.is_some();
        let typing = ctx.text_edit_focused();
        let p = &self.s.prefs;
        // A letter belongs to the text, whatever command has it as its key.
        let no_text = |id: &str| {
            p.key(id).is_some_and(|k| {
                let (m, name) = (k.modifiers, k.logical_key.name());
                let function =
                    name.len() > 1 && name.starts_with('F') && name[1..].parse::<u8>().is_ok();
                m.command || m.ctrl || m.alt || function
            })
        };
        let while_typing =
            |id: &str| (HANDLED.contains(&id) || id.starts_with("app.")) && no_text(id);
        // The start page hides the project, so nothing may change it from there.
        let there = |id: &str| !start || id.starts_with("app.") || id == "project.open";
        let hit = prefs::ids().map(|(id, _)| id).find(|id| {
            (!typing || while_typing(id))
                && there(id)
                && prefs::workspace(id).is_none_or(|w| w == self.workspace)
                && runs(id)
                && self.s.prefs.take(ctx, id)
        });
        if let Some(id) = hit {
            self.after_typing(ctx, Later::Command(id.into()));
        } else if !typing && !start && self.search_key(ctx) {
            self.command("app.search");
        }
    }
    /// Runs it now, or after the field with the keyboard has committed its text at the end of this frame.
    fn after_typing(&mut self, ctx: &egui::Context, what: Later) {
        if ctx.text_edit_focused() {
            leave_field(ctx);
            self.later = Some(what);
            ctx.request_repaint();
            return;
        }
        match what {
            Later::Command(id) => self.command(&id),
            Later::Action(id) => self.action(&id),
        }
    }
    /// "S" also searches, while the search has its default key and nothing else here uses S.
    fn search_key(&self, ctx: &egui::Context) -> bool {
        let s = egui::KeyboardShortcut::new(egui::Modifiers::NONE, egui::Key::S);
        let p = &self.s.prefs;
        let mut others = prefs::ids().filter(|(id, _)| {
            prefs::workspace(id).is_none_or(|w| w == self.workspace) && p.key(id) == Some(s)
        });
        !p.shortcuts.contains_key("app.search")
            && others.next().is_none()
            && ctx.input_mut(|i| i.modifiers.is_none() && i.consume_shortcut(&s))
    }

    fn tabs(&self, workspace: usize) -> Vec<Tab> {
        tabs(&self.s, workspace)
    }
    /// Runs a button of the workspace on screen, or a command.
    fn action(&mut self, id: &str) {
        let handled = match self.workspace {
            0 => schematic::action(&mut self.s, id),
            1 => pcb::action(&mut self.s, id),
            2 => simulate::action(&mut self.s, id),
            3 => board3d::action(&mut self.s, id),
            _ => library::action(&mut self.s, id),
        };
        if !handled {
            self.command(id);
        }
    }

    fn bars(&mut self, ui: &mut egui::Ui) {
        let start = matches!(self.window, Some(Window::Start(_)));
        let draft = library::history(&self.s).filter(|_| self.workspace == LIBRARY);
        let project = (self.s.session.can_undo(), self.s.session.can_redo());
        let (can_undo, can_redo) = draft.unwrap_or(project);
        let title = self.s.session.project().name.clone();
        let p = &self.s.prefs;
        let label = |id: &'static str| Some((id, APP_ACTIONS.iter().find(|a| a.0 == id)?.1));
        // The start page hides the project, so it offers only what is about the program.
        let there = |id: &&str| !start || !MENU[..4].contains(id);
        let menu: Vec<_> = MENU.into_iter().filter(there).filter_map(label).collect();
        let bar = TopBar {
            title: if start { "" } else { &title },
            dirty: self.s.dirty(),
            workspaces: if start { &[] } else { &WORKSPACES },
            can_undo,
            can_redo,
            assistant: self.s.chat.open,
            menu: &menu,
            docks: (!start).then_some([p.left_dock, p.right_dock && !self.yields]),
        };
        let before = self.workspace;
        let hit = cc_ui::shell::top_bar(ui, &bar, &mut self.workspace, &|id| p.key_text(id));
        if let Some(id) = hit {
            self.after_typing(ui.ctx(), Later::Command(id.into()));
        }
        if self.workspace != before && ui.ctx().text_edit_focused() {
            // This one is drawn once more, so that its field commits what was typed.
            leave_field(ui.ctx());
            self.s.go = Workspace::ALL.get(self.workspace).copied();
            self.workspace = before;
        }
        if start {
            return;
        }
        if self.workspace != before {
            self.tab = 0;
            self.s.pointer.away = true;
        }
        let tabs = self.tabs(self.workspace);
        let here = |id: &str| tabs.iter().any(|t| has(t, id));
        // The tab's own main action, or that of the workspace.
        let now = |id: &&str| tabs.get(self.tab).is_some_and(|t| has(t, id));
        let mut mains = MAIN[self.workspace].iter().copied();
        let main = mains
            .clone()
            .find(now)
            .or_else(|| mains.find(|id| here(id)));
        let (p, workspace) = (&self.s.prefs, self.workspace);
        let key = |id: &str| key_of(p, workspace, id);
        if let Some(id) = cc_ui::shell::toolbar(ui, &tabs, &mut self.tab, main, &key) {
            self.after_typing(ui.ctx(), Later::Action(id));
        }
    }

    fn search(&mut self, ctx: &egui::Context) {
        let Some(mut palette) = self.palette.take() else {
            return;
        };
        let mut open = true;
        let hit = palette.show(ctx, &mut open);
        if open {
            self.palette = Some(palette);
        }
        let Some(target) = hit else { return };
        if matches!(self.window, Some(Window::Start(_))) {
            self.window = None;
        }
        match target {
            palette::Target::Action(workspace, id) => {
                if self.workspace != workspace {
                    (self.workspace, self.tab) = (workspace, 0);
                }
                self.action(&id);
            }
            palette::Target::Command(id) => self.command(&id),
            palette::Target::Place(place) => {
                self.workspace = palette::reveal(&mut self.s, &place, self.workspace);
                self.tab = 0;
            }
        }
    }

    fn window(&mut self, ctx: &egui::Context) {
        if !self.s.notes.is_empty() {
            self.window = Some(Window::Notes(std::mem::take(&mut self.s.notes)));
        }
        if crate::panel::asked() {
            self.window = Some(Window::Panel(Default::default()));
        }
        let Some(mut window) = self.window.take() else {
            return;
        };
        let (mut next, mut libraries, mut discarded) = (None, false, None);
        let saved = self.s.saved_revision;
        let open = match &mut window {
            // Drawn in place of the workspace.
            Window::Start(_) => true,
            Window::Open { path, found } => {
                cc_ui::shell::window(ctx, "open", t("Open project"), 520.0, |ui| {
                    let entered = forms::text_row(ui, t("Project folder"), path)
                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    forms::heading(ui, t("In Documents/CircuitCraft"));
                    if found.is_empty() {
                        ui.weak(t("No saved projects yet. Saved projects appear here."));
                    }
                    let mut chosen = None;
                    egui::ScrollArea::vertical()
                        .max_height(280.0)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for p in found.iter() {
                                if start::project(ui, p, true) {
                                    chosen = Some(p.clone());
                                }
                            }
                        });
                    let clicked = ui
                        .with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            forms::push_button(ui, t("Open"), true)
                        })
                        .inner;
                    if (entered || clicked) && !path.trim().is_empty() {
                        chosen = Some(expand_home(path.trim()));
                    }
                    next = chosen.map(Next::Open);
                })
            }
            Window::Notes(lines) => list(
                ctx,
                "Imported with changes",
                "The project is open. These things differ from the KiCad files:",
                lines,
            ),
            Window::Unrouted(lines) => {
                let mut again = false;
                let about = "Everything else is routed. These need your attention:";
                let open = list_with(ctx, "Autorouter", about, lines, |ui| {
                    ui.add_space(8.0);
                    ui.label(t("Other tracks can make room; locked ones and pairs stay."));
                    let free = self.s.work.is_none();
                    again = forms::push_button(ui, t("Move other tracks and try again"), free);
                });
                if again {
                    self.command("route.rip");
                    return;
                }
                open
            }
            Window::Panel(form) => crate::panel::show(ctx, &mut self.s, form),
            Window::Preferences(page) => {
                let before = self.s.prefs.folders.clone();
                let open = page.show(ctx, &mut self.s, &mut libraries);
                libraries |= self.s.prefs.folders != before;
                open
            }
            Window::Recover => self.recover(ctx),
            Window::Revert => self.revert(ctx),
            Window::Earlier(all) => {
                let (open, chosen) = more::earlier(ctx, all);
                next = chosen.map(Next::Earlier);
                open
            }
            Window::Messages => more::messages(ctx, &self.messages),
            Window::Shortcuts => more::shortcuts(ctx, &self.s.prefs),
            Window::News(lines, home) => {
                let open = guide::show_news(ctx, lines);
                if !open && *home {
                    self.command("app.home");
                    return;
                }
                open
            }
            Window::About(filter) => more::about(ctx, filter, &self.tools, self.keep.logs()),
            Window::Unsaved(then) => {
                let name = &self.s.session.project().name;
                let title = format!("Save the changes to \"{name}\"?");
                let parts = library::unsaved(&self.s);
                let names: Vec<_> = parts.iter().map(|p| p.name.as_str()).collect();
                let mut text = "They are lost if you do not save them.".to_owned();
                if !names.is_empty() {
                    let names = names.join(", ");
                    text = format!("Not saved in the Library: {names}.\n{text}");
                }
                let answers = ["Cancel", "Discard changes", "Save"];
                match cc_ui::shell::confirm(ctx, &title, &text, &answers) {
                    None => true,
                    Some(answer) => {
                        match answer {
                            1 => {
                                discarded = Some(library::take_drafts(&mut self.s));
                                self.s.saved_revision = self.s.session.revision();
                            }
                            2 if library::save_all(&mut self.s) && self.s.dirty() => {
                                self.s.save();
                            }
                            _ => {}
                        }
                        // Not when saving failed.
                        next = (answer > 0 && !self.unsaved()).then(|| then.clone());
                        false
                    }
                }
            }
        };
        if open {
            self.window = Some(window);
        }
        if libraries {
            self.read_libraries(ctx);
        }
        if let Some(next) = next
            && !self.go_on(next, Some(ctx))
            && let Some(drafts) = discarded
        {
            // The changes are still here, so they are still unsaved.
            self.s.saved_revision = saved;
            library::restore(&mut self.s, drafts);
        }
    }

    /// The notice, or the running background job and its cancel button.
    fn toast(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let (action, tone) = (self.s.action.take(), self.s.tone.take());
        if let Some(text) = self.s.notice.take() {
            let tone = tone.unwrap_or(Tone::Plain);
            let least = match tone {
                Tone::Error => 12.0,
                Tone::Warning => 8.0,
                _ => 4.0,
            };
            // Long notices stay long enough to be read.
            let until = now + f64::max(least, text.len() as f64 * 0.06);
            if self.messages.len() >= MESSAGES {
                self.messages.remove(0);
            }
            self.messages.push((keep::now(), tone, text.clone()));
            self.toast = Some(Toast {
                tone,
                text,
                action,
                until,
            });
        }
        if let Some(toast) = self.toast.take_if(|t| now >= t.until) {
            drop(toast);
        }
        if let Some(toast) = &mut self.toast {
            let action = toast.action;
            match cc_ui::shell::toast(ctx, toast.tone, &toast.text, action.map(|a| a.0)) {
                Some(Hit::Read) => toast.until = toast.until.max(now + 2.0),
                Some(hit) => {
                    self.toast = None;
                    if let (Hit::Action, Some((_, id))) = (hit, action) {
                        self.command(id);
                    }
                }
                None => {}
            }
            if let Some(toast) = &self.toast {
                let wait = std::time::Duration::from_secs_f64((toast.until - now).max(0.0));
                ctx.request_repaint_after(wait);
            }
        } else if let Some(w) = &self.s.work {
            if cc_ui::shell::busy(ctx, &w.label, w.cancel.is_cancelled()) {
                w.cancel.cancel();
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if self.s.work.is_some() {
            // Its result is collected here, frame by frame.
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn capture(&mut self, ctx: &egui::Context) {
        if self.screenshot.is_none() {
            return;
        }
        ctx.request_repaint();
        self.frames += 1;
        if self.frames < 10 {
            return;
        }
        if let Some(path) = self.screenshot.take() {
            let done = ctx.clone();
            ctx.request_screenshot(move |image| {
                if let Err(e) = write_png(&path, &image) {
                    eprintln!("{}: {e}", path.display());
                }
                done.send_viewport_cmd(egui::ViewportCommand::Close);
            });
        }
    }
}

fn write_png(path: &std::path::Path, image: &egui::ColorImage) -> Result<(), String> {
    let png = egui::IconData {
        rgba: image.as_raw().to_vec(),
        width: image.resolution()[0] as u32,
        height: image.resolution()[1] as u32,
    }
    .to_png_bytes()?;
    std::fs::write(path, png).map_err(|e| e.to_string())
}

fn expand_home(path: &str) -> String {
    let rest = path.strip_prefix("~/").or(path.strip_prefix("~\\"));
    match (rest, crate::prefs::home()) {
        (Some(rest), Some(home)) => home.join(rest).to_string_lossy().into_owned(),
        _ => path.to_owned(),
    }
}

/// The main action of each workspace: the first of these that has a button.
const MAIN: [&[&str]; 5] = [
    &["board.update_from_schematic"],
    &["route.auto", "drc.run", "window.output"],
    &["sim.run"],
    &[],
    &["part.save"],
];
/// A window with a line of introduction and a list. false once it is closed.
fn list(ctx: &egui::Context, title: &str, about: &str, lines: &[String]) -> bool {
    list_with(ctx, title, about, lines, |_| {})
}
fn list_with(
    ctx: &egui::Context,
    title: &str,
    about: &str,
    lines: &[String],
    below: impl FnOnce(&mut egui::Ui),
) -> bool {
    cc_ui::shell::window(ctx, "notes", t(title), 640.0, |ui| {
        ui.label(t(about));
        ui.add_space(8.0);
        egui::ScrollArea::vertical()
            .max_height(360.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for n in lines {
                    let mut n = n.clone();
                    if let Some(first) = n.get_mut(..1) {
                        first.make_ascii_uppercase();
                    }
                    ui.add(egui::Label::new(format!("•  {n}")).wrap());
                    ui.add_space(4.0);
                }
            });
        below(ui);
    })
}
fn tabs(s: &AppState, workspace: usize) -> Vec<Tab> {
    match workspace {
        0 => schematic::tabs(s),
        1 => pcb::tabs(s),
        2 => simulate::tabs(s),
        3 => board3d::tabs(s),
        _ => library::tabs(s),
    }
}
fn has(tab: &Tab, id: &str) -> bool {
    let mut buttons = tab.sections.iter().flat_map(|s| &s.buttons);
    buttons.any(|b| b.id == id)
}
/// The shortcut of a toolbar button: its own command, or the one its tool stands for ("tool.wire" is
/// `schematic.wire`).
fn key_of(p: &prefs::Prefs, workspace: usize, id: &str) -> String {
    let own = p.key_text(id);
    if !own.is_empty() {
        return own;
    }
    let name = id.strip_prefix("tool.").unwrap_or(id);
    let groups: &[&str] = match workspace {
        0 => &["schematic", "edit"],
        1 => &["route", "board", "pour", "edit"],
        _ => &[],
    };
    let keys = groups.iter().map(|g| p.key_text(&format!("{g}.{name}")));
    keys.into_iter().find(|k| !k.is_empty()).unwrap_or_default()
}
impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
    fn on_exit(&mut self) {
        self.leave();
    }
}

impl App {
    fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let open = |app: &Self| app.palette.is_some() || app.window.is_some();
        // The start page is not a window: menus work beside it.
        let above = |app: &Self| {
            app.palette.is_some()
                || matches!(&app.window, Some(w) if !matches!(w, Window::Start(_)))
        };
        let before = above(self);
        self.surroundings(&ctx);
        self.shortcuts(&ctx);
        let modal = open(self);
        if self.palette.is_none()
            && matches!(self.window, Some(Window::Start(_)))
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.window = None;
        }
        self.search(&ctx);
        self.window(&ctx);
        if modal {
            // The workspaces below must not react to keys meant for the window on top.
            ctx.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
            });
        }
        self.s.poll_work();
        self.s.libraries.poll();
        self.s.here = Workspace::ALL[self.workspace.min(LIBRARY)];
        chat::poll(&ctx, &mut self.s);
        self.s.pointer.canvas = Default::default();
        pcb::poll(&ctx, &mut self.s);
        self.guard_close(&ctx);
        self.yields = self.makes_room(ctx.content_rect().width());
        let p = &self.s.prefs;
        dock::set_open(&ctx, [p.left_dock, p.right_dock && !self.yields]);
        self.bars_and_workspace(ui);
        if let Some(what) = self.later.take() {
            self.after_typing(&ctx, what);
            ctx.request_repaint();
        }
        if let Some(to) = self.s.go.take() {
            if self.workspace != to as usize {
                (self.workspace, self.tab) = (to as usize, 0);
            }
            ctx.request_repaint();
        }
        if std::mem::take(&mut self.s.parts.open_preferences) {
            self.window = Some(Window::Preferences(preferences::Page::libraries()));
        }
        if above(self) && !before {
            // A menu left open below would take the Escape meant for the window.
            egui::Popup::close_all(&ctx);
        }
        if open(self) && !modal {
            ctx.request_repaint();
        }
        if Tokens::get(&ctx).dark == self.s.prefs.light {
            theme(self.s.prefs.light).apply(&ctx);
            ctx.request_repaint();
        }
        if let Err(e) = self.store.sync(&self.s.prefs) {
            self.s.fail(e);
        }
        self.show_tour(&ctx);
        crate::pointer::paint(&ctx, &self.s);
        self.toast(&ctx);
        self.comfort(&ctx);
        self.focus(&ctx);
        self.capture(&ctx);
    }
    /// Applies size of text, motion and layer colors when they change. Cmd and + or - change the size as well.
    fn comfort(&mut self, ctx: &egui::Context) {
        let p = &mut self.s.prefs;
        let on_screen = (ctx.zoom_factor() * 100.0).round() as u32;
        if p.text == self.comfort.0 && on_screen != p.text {
            p.text = on_screen.clamp(90, 150);
        }
        if on_screen != p.text {
            ctx.set_zoom_factor(p.text as f32 / 100.0);
        }
        let still = p.still || self.still.load(std::sync::atomic::Ordering::Relaxed);
        if still != self.comfort.1 {
            motion(ctx, if still { 0.0 } else { 0.12 });
        }
        self.comfort = (p.text, still);
        cc_look::EdaTokens::set_safe(p.safe_colors);
    }
    /// A ring around what has the keyboard, for controls that draw none of their own.
    fn focus(&mut self, ctx: &egui::Context) {
        let (tab, press) = ctx.input(|i| (i.key_pressed(egui::Key::Tab), i.pointer.any_pressed()));
        self.tabbing = (self.tabbing || tab) && !press;
        let id = ctx.memory(|m| m.focused()).filter(|_| self.tabbing);
        let Some(r) = id.and_then(|id| ctx.read_response(id)) else {
            return;
        };
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("cc_focus"));
        let edge = egui::Stroke::new(1.5, Tokens::get(ctx).accent);
        let inside = egui::StrokeKind::Inside;
        ctx.layer_painter(layer)
            .rect_stroke(r.interact_rect, Tokens::RADIUS, edge, inside);
    }

    /// Beside the assistant and both docks a narrow window leaves the canvas no room, so the right dock goes
    /// unless the active tool asks for something there.
    fn makes_room(&self, width: f32) -> bool {
        let s = &self.s;
        let asks = match self.workspace {
            0 => ["sheet", "port", "text", "annotate", "replace"].contains(&&*s.schematic.tool),
            1 => s.board.tool != "select",
            _ => false,
        };
        let left = s.prefs.left_dock && self.workspace != 3;
        let left = if left { cc_ui::dock::LEFT } else { 0.0 };
        let canvas = width - CHAT - cc_ui::dock::RIGHT - left;
        s.chat.open && s.prefs.right_dock && !self.keep_right && !asks && canvas < 560.0
    }

    fn bars_and_workspace(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let t = Tokens::get(&ctx);
        Panel::top("cc_bars")
            .show_separator_line(false)
            .frame(Frame::NONE.fill(t.app_bar))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.bars(ui);
            });
        if self.s.chat.open {
            Panel::right("cc_chat")
                .exact_size(CHAT)
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::NONE.fill(t.app_bar).inner_margin(egui::Margin {
                    left: 0,
                    right: 8,
                    top: 4,
                    bottom: 8,
                }))
                .show(ui, |ui| {
                    cc_ui::dock::surface(ui, |ui| chat::show(ui, &mut self.s))
                });
        }
        if let Some(Window::Start(recent)) = &self.window {
            let title = self.s.session.project().name.clone();
            let setup = start::Setup {
                libraries: self.s.has_libraries(),
                ngspice: self.tools.ngspice(),
            };
            let hit = start::show(ui, recent, &title, &setup);
            match hit {
                Some(start::Event::Example(n)) => _ = self.go_on(Next::Example(n), None),
                Some(start::Event::Folders) => self.s.parts.open_preferences = true,
                Some(start::Event::Check) => {
                    self.tools.check(&ctx);
                    self.read_libraries(&ctx);
                }
                Some(start::Event::Command(id)) => self.command(id),
                Some(start::Event::Open(path)) => _ = self.go_on(Next::Open(path), None),
                Some(start::Event::Back) => self.window = None,
                None => {}
            }
            return;
        }
        egui::CentralPanel::default()
            .frame(
                Frame::NONE
                    .fill(t.app_bar)
                    .inner_margin(egui::Margin::symmetric(4, 0)),
            )
            .show(ui, |ui| match self.workspace {
                0 => schematic::show(ui, &mut self.s),
                1 => pcb::show(ui, &mut self.s),
                2 => simulate::show(ui, &mut self.s),
                3 => board3d::show(ui, &mut self.s),
                _ => library::show(ui, &mut self.s),
            });
    }
}

#[cfg(test)]
mod channels;
#[cfg(test)]
mod drive;
#[cfg(test)]
mod far;
#[cfg(test)]
mod helper;
#[cfg(test)]
mod look;
#[cfg(test)]
mod monkey;
#[cfg(test)]
mod reach;
#[cfg(test)]
mod render;
#[cfg(test)]
mod sessions;
#[cfg(test)]
mod tests;
