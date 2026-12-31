use crate::prefs::{self, APP_ACTIONS, Store};
use crate::state::AppState;
use crate::{board3d, chat, library, pcb, schematic, simulate};
use cc_look::Tokens;
use cc_look::text::t;
use cc_ui::{forms, tree};
use eframe::icon_data::IconDataExt as _;
use egui::{Frame, Panel};
use serde_json::json;
use std::path::PathBuf;

const WORKSPACES: [&str; 5] = ["Schematic", "PCB", "Simulate", "3D", "Library"];
const LIBRARY: usize = 4;
const NOTICE_SECONDS: f64 = 4.0;
const NOTICE_WIDTH: f32 = 480.0;
/// These need parameters, but the shell fills them in or asks for them.
const HANDLED: [&str; 2] = ["project.save", "project.open"];

/// The window open over the workspace.
#[derive(Clone, Debug, PartialEq)]
enum Window {
    Start,
    Open {
        path: String,
        found: Vec<PathBuf>,
    },
    Preferences {
        /// The command whose new key is being recorded.
        listening: Option<&'static str>,
        problem: Option<String>,
    },
}

struct App {
    s: AppState,
    workspace: usize,
    tab: usize,
    search: bool,
    query: String,
    window: Option<Window>,
    store: Store,
    /// The visible notice and the time it closes.
    toast: Option<(String, f64)>,
    screenshot: Option<PathBuf>,
    frames: u32,
}

pub fn run() -> Result<(), String> {
    let workspace = match std::env::var("CIRCUITCRAFT_WORKSPACE").as_deref() {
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
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_title("CircuitCraft")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1280.0, 720.0]),
        ..Default::default()
    };
    eframe::run_native(
        "CircuitCraft",
        options,
        Box::new(move |cc| {
            let session = cc_engine::Session::new(cc_model::samples::divider());
            let (store, notice) = Store::open(path);
            let mut app = App::new(AppState::new(session), store);
            app.s.notice = notice;
            app.s.prefs.light = light.unwrap_or(app.s.prefs.light);
            app.s.chat.open = std::env::var_os("CIRCUITCRAFT_CHAT").is_some();
            app.workspace = workspace;
            app.screenshot = screenshot;
            theme(app.s.prefs.light).apply(&cc.egui_ctx);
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

/// The parameters a command cannot run without.
fn required(input: &str) -> Vec<String> {
    let schema = serde_json::from_str::<serde_json::Value>(input).unwrap_or_default();
    let names = schema["required"].as_array().into_iter().flatten();
    names
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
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
        App {
            s,
            workspace: 0,
            tab: 0,
            search: false,
            query: String::new(),
            window: None,
            store,
            toast: None,
            screenshot: None,
            frames: 0,
        }
    }

    /// With unsaved changes, the first close request warns; a second one at the same revision closes.
    fn guard_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let part = !library::unsaved(&self.s).is_empty();
        if !(self.s.dirty() || part) || self.s.warned("close") {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        self.s.notice = Some(
            if part {
                "A part in the Library has unsaved changes. Save it there; closing again discards them."
            } else {
                "You have unsaved changes. Press Cmd+S to save; closing again discards them."
            }
            .into(),
        );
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
        match id {
            "project.save" => self.s.save(),
            "project.new" | "project.sample" => {
                if self.s.replace(id, json!({})) {
                    self.window = None;
                }
            }
            "project.open" => {
                self.window = Some(Window::Open {
                    path: String::new(),
                    found: crate::state::projects_dir()
                        .map(|d| crate::state::projects_in(&d))
                        .unwrap_or_default(),
                });
            }
            "app.preferences" => {
                self.window = Some(Window::Preferences {
                    listening: None,
                    problem: None,
                });
            }
            "app.search" => {
                self.search = true;
                self.query.clear();
            }
            // These run in the background through their workspace.
            "route.auto" | "drc.run" => {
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
                    self.s.notice = Some(format!(
                        "{} needs parameters: {}. Use its tool in the workspace or ask the assistant.",
                        spec.map_or(id, |c| c.label),
                        missing.join(", ")
                    ));
                }
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.search || self.window.is_some() {
            return;
        }
        let typing = ctx.text_edit_focused();
        let while_typing = |id| HANDLED.contains(&id) || id == "app.preferences";
        let hit = prefs::ids().map(|(id, _)| id).find(|id| {
            (!typing || while_typing(*id))
                && prefs::workspace(id).is_none_or(|w| w == self.workspace)
                && runs(id)
                && self.s.prefs.take(ctx, id)
        });
        if let Some(id) = hit {
            if id == "project.save" {
                // The field being edited commits its text when it loses focus.
                ctx.memory_mut(|m| m.focused().into_iter().for_each(|id| m.surrender_focus(id)));
            }
            self.command(id);
        }
    }

    fn bars(&mut self, ui: &mut egui::Ui) {
        let title = self.s.session.project().name.clone();
        let draft = library::history(&self.s).filter(|_| self.workspace == LIBRARY);
        let project = (self.s.session.can_undo(), self.s.session.can_redo());
        let (can_undo, can_redo) = draft.unwrap_or(project);
        let hit = cc_ui::shell::app_bar(ui, &title, self.s.dirty(), can_undo, can_redo);
        match hit.as_deref() {
            Some("home") => self.window = Some(Window::Start),
            Some("save") => self.command("project.save"),
            Some("undo") => self.command("edit.undo"),
            Some("redo") => self.command("edit.redo"),
            Some("assistant") => self.s.chat.open = !self.s.chat.open,
            Some("theme") => self.s.prefs.light = !self.s.prefs.light,
            Some("settings") => self.command("app.preferences"),
            _ => {}
        }
        let tabs = match self.workspace {
            0 => schematic::tabs(&self.s),
            1 => pcb::tabs(&self.s),
            2 => simulate::tabs(&self.s),
            3 => board3d::tabs(&self.s),
            _ => library::tabs(&self.s),
        };
        let before = self.workspace;
        let hit = cc_ui::shell::ribbon(ui, &WORKSPACES, &mut self.workspace, &tabs, &mut self.tab);
        if self.workspace != before {
            self.tab = 0;
        } else if let Some(id) = hit {
            let handled = match self.workspace {
                0 => schematic::action(&mut self.s, &id),
                1 => pcb::action(&mut self.s, &id),
                2 => simulate::action(&mut self.s, &id),
                3 => board3d::action(&mut self.s, &id),
                _ => library::action(&mut self.s, &id),
            };
            if !handled {
                self.command(&id);
            }
        }
    }

    fn search(&mut self, ctx: &egui::Context) {
        if !self.search {
            return;
        }
        let items: Vec<_> = prefs::ids()
            .filter(|(id, _)| *id != "app.search")
            .map(|(id, label)| {
                let mut hint = self.s.prefs.key_text(id);
                if !runs(id) {
                    let gap = if hint.is_empty() { "" } else { "   " };
                    hint = format!("{}{gap}{hint}", t("Needs parameters"));
                }
                (id.to_owned(), label.to_owned(), hint)
            })
            .collect();
        if let Some(id) =
            cc_ui::shell::command_search(ctx, &mut self.search, &mut self.query, &items)
        {
            self.search = false;
            self.command(&id);
        }
    }

    fn window(&mut self, ctx: &egui::Context) {
        let Some(mut window) = self.window.take() else {
            return;
        };
        let mut command = None;
        let mut open_path = None;
        let open = match &mut window {
            Window::Start => cc_ui::shell::window(ctx, "home", t("Start"), 480.0, |ui| {
                ui.horizontal(|ui| {
                    for (id, label) in [
                        ("project.new", "New"),
                        ("project.sample", "Sample"),
                        ("project.open", "Open…"),
                    ] {
                        if forms::push_button(ui, t(label), false) {
                            command = Some(id);
                        }
                    }
                });
                forms::heading(ui, t("Recent projects"));
                open_path = folders(ui, &self.s.prefs.recent, t("No recent projects"));
            }),
            Window::Open { path, found } => {
                cc_ui::shell::window(ctx, "open", t("Open project"), 480.0, |ui| {
                    let entered = forms::text_row(ui, t("Folder"), path)
                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let clicked = forms::push_button(ui, t("Open"), true);
                    if (entered || clicked) && !path.trim().is_empty() {
                        open_path = Some(expand_home(path.trim()));
                    }
                    forms::heading(ui, t("Projects in Documents/CircuitCraft"));
                    let found: Vec<_> = found
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect();
                    open_path = folders(ui, &found, t("No projects")).or(open_path.take());
                })
            }
            Window::Preferences { listening, problem } => {
                preferences(ctx, &mut self.s.prefs, listening, problem)
            }
        };
        if open {
            self.window = Some(window);
        }
        if let Some(id) = command {
            self.command(id);
        }
        if let Some(path) = open_path
            && self.s.replace("project.open", json!({ "path": path }))
        {
            self.window = None;
        }
    }

    /// The running background job and its cancel button.
    fn work(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.s.work else { return };
        let t = Tokens::get(ctx);
        egui::Area::new(egui::Id::unique("cc_work"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -120.0])
            .show(ctx, |ui| {
                Frame::popup(ui.style())
                    .fill(t.panel_header)
                    .stroke(egui::Stroke::new(1.0, t.border))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.colored_label(t.text, &w.label);
                            let stopping = w.cancel.is_cancelled();
                            if ui
                                .add_enabled(!stopping, egui::Button::new("Cancel"))
                                .clicked()
                            {
                                w.cancel.cancel();
                            }
                        });
                    });
            });
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }

    fn toast(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if let Some(text) = self.s.notice.take() {
            // Long notices stay long enough to be read.
            let seconds = NOTICE_SECONDS.max(text.len() as f64 * 0.06);
            self.toast = Some((text, now + seconds));
        }
        let Some((text, until)) = &self.toast else {
            return;
        };
        if now >= *until {
            self.toast = None;
            return;
        }
        let t = Tokens::get(ctx);
        egui::Area::new(egui::Id::unique("cc_notice"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -72.0])
            .interactable(false)
            .default_width(NOTICE_WIDTH)
            .show(ctx, |ui| {
                ui.set_max_width(NOTICE_WIDTH);
                Frame::popup(ui.style())
                    .fill(t.panel_header)
                    .stroke(egui::Stroke::new(1.0, t.border))
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(text).color(t.text)).wrap());
                    });
            });
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(*until - now));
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

/// Clickable project folders; returns the chosen path.
fn folders(ui: &mut egui::Ui, paths: &[String], empty: &str) -> Option<String> {
    if paths.is_empty() {
        ui.weak(empty);
        return None;
    }
    let rows: Vec<_> = paths
        .iter()
        .map(|p| tree::Row {
            id: p.clone(),
            label: p.clone(),
            icon: "folder".into(),
            depth: 0,
            open: None,
            visible: None,
            selected: false,
        })
        .collect();
    match ui.scope(|ui| tree::list(ui, &rows)).inner {
        Some(tree::Event::Select(path)) => Some(path),
        _ => None,
    }
}

fn expand_home(path: &str) -> String {
    match (path.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest).to_string_lossy().into_owned(),
        _ => path.to_owned(),
    }
}

/// `false` when the window was closed.
fn preferences(
    ctx: &egui::Context,
    p: &mut prefs::Prefs,
    listening: &mut Option<&'static str>,
    problem: &mut Option<String>,
) -> bool {
    if let Some(id) = *listening
        && let Some(key) = prefs::record(ctx)
    {
        *listening = None;
        if key.logical_key != egui::Key::Escape {
            *problem = p.set_key(id, Some(key)).err().map(in_use);
        }
    }
    cc_ui::shell::window(ctx, "settings", t("Preferences"), 520.0, |ui| {
        let mut theme = usize::from(p.light);
        if forms::choice_row(ui, t("Theme"), &[t("Dark"), t("Light")], &mut theme) {
            p.light = theme == 1;
        }
        let modes = chat::MODES.map(|m| m.0);
        forms::choice_row(ui, t("Assistant may"), &modes, &mut p.permission);
        forms::check_row(ui, t("Schematic grid"), &mut p.schematic_grid);
        forms::check_row(ui, t("Board grid"), &mut p.board_grid);
        forms::check_row(ui, t("Push tracks aside"), &mut p.push);
        forms::heading(ui, t("Shortcuts"));
        if let Some(text) = problem {
            ui.colored_label(Tokens::get(ui.ctx()).warning, text.as_str());
        }
        if forms::push_button(ui, t("Reset all shortcuts"), false) {
            p.shortcuts.clear();
            (*listening, *problem) = (None, None);
        }
        for (id, label) in prefs::ids() {
            if !runs(id) && p.key(id).is_none() {
                continue;
            }
            // Two commands can have the same label, but not the same id.
            let row = ui.push_id(id, |ui| {
                let changed = p.shortcuts.contains_key(id);
                let key = p.key_text(id);
                let key = if key.is_empty() { t("None") } else { &key };
                forms::key_row(ui, label, key, *listening == Some(id), changed)
            });
            match row.inner {
                Some(forms::KeyAction::Listen) => {
                    (*listening, *problem) = (Some(id), None);
                }
                Some(forms::KeyAction::Reset) => {
                    *problem = p.set_key(id, None).err().map(in_use);
                }
                None => {}
            }
        }
    })
}

fn in_use(label: &str) -> String {
    format!("That key already belongs to \"{label}\". Change that shortcut first.")
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl App {
    fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.shortcuts(&ctx);
        let modal = self.search || self.window.is_some();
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
        chat::poll(&ctx, &mut self.s);
        self.guard_close(&ctx);
        self.bars_and_workspace(ui);
        if (self.search || self.window.is_some()) && !modal {
            ctx.request_repaint();
        }
        if Tokens::get(&ctx).dark == self.s.prefs.light {
            theme(self.s.prefs.light).apply(&ctx);
            ctx.request_repaint();
        }
        if let Err(e) = self.store.sync(&self.s.prefs) {
            self.s.notice = Some(e);
        }
        self.work(&ctx);
        self.toast(&ctx);
        self.capture(&ctx);
    }

    fn bars_and_workspace(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let t = Tokens::get(&ctx);
        Panel::top("cc_bars")
            .frame(Frame::NONE.fill(t.toolbar))
            .show(ui, |ui| self.bars(ui));
        if self.s.chat.open {
            Panel::right("cc_chat")
                .exact_size(360.0)
                .resizable(false)
                .frame(Frame::NONE.fill(t.panel))
                .show(ui, |ui| chat::show(ui, &mut self.s));
        }
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(t.canvas))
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
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, Pos2, Rect, Shape, pos2};
    const SCREEN: Rect = Rect {
        min: Pos2::ZERO,
        max: pos2(1280.0, 720.0),
    };
    fn app() -> App {
        let session = cc_engine::Session::new(cc_model::samples::divider());
        let mut app = App::new(AppState::new(session), Store::open(None).0);
        app.s.chat.agents = Some(Vec::new());
        app
    }
    /// Every text drawn in one frame: the text, its box and the clip box.
    fn frame(app: &mut App, ctx: &egui::Context, events: Vec<Event>) -> Vec<(String, Rect, Rect)> {
        fn walk(shape: &Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect)>) {
            match shape {
                Shape::Vec(list) => list.iter().for_each(|s| walk(s, clip, out)),
                Shape::Text(t) => {
                    let ink = t.galley.rect.translate(t.pos.to_vec2());
                    out.push((t.galley.text().to_owned(), ink, clip));
                }
                _ => {}
            }
        }
        let input = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            focused: true,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        let mut out = Vec::new();
        for s in &output.shapes {
            walk(&s.shape, s.clip_rect, &mut out);
        }
        out
    }
    fn click(app: &mut App, ctx: &egui::Context, pos: Pos2) -> Vec<(String, Rect, Rect)> {
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(app, ctx, vec![Event::PointerMoved(pos)]);
        frame(app, ctx, vec![button(true)]);
        frame(app, ctx, vec![button(false)]);
        frame(app, ctx, vec![]);
        frame(app, ctx, vec![])
    }
    fn press(app: &mut App, ctx: &egui::Context, key: Key, modifiers: Modifiers) {
        let key = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        frame(app, ctx, vec![key]);
        frame(app, ctx, vec![]);
    }
    /// The Library with one unsaved pin added to a part.
    fn app_with_draft(ctx: &egui::Context) -> App {
        let mut app = app();
        app.workspace = LIBRARY;
        frame(&mut app, ctx, vec![]);
        library::action(&mut app.s, "part.pin");
        frame(&mut app, ctx, vec![]);
        assert_eq!(library::unsaved(&app.s).len(), 1);
        app
    }
    #[test]
    fn library_undo_and_save_go_to_the_part_draft() {
        let ctx = egui::Context::default();
        let mut app = app_with_draft(&ctx);
        // An older project step must not be touched while the draft has history.
        let size = json!({"width": 60_000_000, "height": 50_000_000});
        app.s.run("board.outline", size).unwrap();
        let before = app.s.session.project().clone();
        press(&mut app, &ctx, Key::Z, Modifiers::COMMAND);
        assert!(library::unsaved(&app.s).is_empty());
        press(&mut app, &ctx, Key::Z, Modifiers::COMMAND);
        assert_eq!(*app.s.session.project(), before);
        let redo = Modifiers::COMMAND | Modifiers::SHIFT;
        press(&mut app, &ctx, Key::Z, redo);
        assert_eq!(library::unsaved(&app.s).len(), 1);
        assert_eq!(*app.s.session.project(), before);
        press(&mut app, &ctx, Key::S, Modifiers::COMMAND);
        let done = library::unsaved(&app.s).is_empty();
        assert!(done, "{:?}", app.toast);
        assert_ne!(*app.s.session.project(), before);
        assert_eq!(app.s.path, None);
        // Without draft changes the project gets the undo.
        press(&mut app, &ctx, Key::Z, Modifiers::COMMAND);
        assert_eq!(*app.s.session.project(), before);
    }
    #[test]
    fn unsaved_draft_stops_close_and_new_once() {
        let ctx = egui::Context::default();
        let mut app = app_with_draft(&ctx);
        assert!(!app.s.dirty());
        let close = |app: &mut App| {
            let mut input = egui::RawInput::default();
            let view = input.viewports.entry(input.viewport_id).or_default();
            view.events.push(egui::ViewportEvent::Close);
            let mut out = ctx.run_ui(input, |ui| app.guard_close(ui.ctx()));
            out.textures_delta.clear();
            let sent = &out.viewport_output[&egui::ViewportId::ROOT].commands;
            sent.contains(&egui::ViewportCommand::CancelClose)
        };
        assert!(close(&mut app));
        assert!(app.s.notice.take().unwrap().contains("Library"));
        assert!(!app.s.replace("project.new", json!({})));
        assert!(app.s.notice.take().unwrap().contains("Library"));
        assert!(close(&mut app), "another action has its own warning");
        assert!(!close(&mut app));
        assert!(!app.s.replace("project.new", json!({})));
        assert!(app.s.replace("project.new", json!({})));
        assert!(library::unsaved(&app.s).is_empty());
    }
    fn at(texts: &[(String, Rect, Rect)], what: &str) -> Pos2 {
        let hit = texts.iter().rev().find(|(t, ..)| t == what);
        hit.unwrap_or_else(|| panic!("{what} is not drawn"))
            .1
            .center()
    }
    /// Whole texts only: inside their clip box and inside the screen.
    fn assert_whole<'a>(texts: impl IntoIterator<Item = &'a (String, Rect, Rect)>, place: &str) {
        for (text, ink, clip) in texts {
            let room = clip.intersect(SCREEN).expand(1.0);
            assert!(
                room.contains_rect(*ink),
                "{place}: {text:?} {ink:?} {clip:?}"
            );
        }
    }
    #[test]
    fn bars_fit_the_smallest_window_in_every_workspace() {
        for (workspace, name) in WORKSPACES.iter().enumerate() {
            for tab in 0..6 {
                let (mut app, ctx) = (app(), egui::Context::default());
                (app.workspace, app.tab, app.s.chat.open) = (workspace, tab, true);
                frame(&mut app, &ctx, vec![]);
                let texts = frame(&mut app, &ctx, vec![]);
                assert_whole(texts.iter().filter(|t| t.1.top() < 152.0), name);
            }
        }
    }
    #[test]
    fn workspace_menu_shows_all_five_and_switches() {
        let (mut app, ctx) = (app(), egui::Context::default());
        frame(&mut app, &ctx, vec![]);
        let texts = click(&mut app, &ctx, pos2(44.0, 90.0));
        let menu: Vec<_> = texts
            .iter()
            .filter(|t| WORKSPACES.contains(&t.0.as_str()) && t.1.top() > 150.0)
            .collect();
        assert_eq!(menu.len(), 5, "{menu:?}");
        assert_whole(menu, "menu");
        click(&mut app, &ctx, at(&texts, "Library"));
        assert_eq!(app.workspace, 4);
    }
    #[test]
    fn windows_fit_and_close() {
        let (mut app, ctx) = (app(), egui::Context::default());
        for id in ["project.open", "app.preferences"] {
            app.command(id);
            // Do not list the real projects folder.
            if let Some(Window::Open { found, .. }) = &mut app.window {
                *found = (0..40).map(|n| format!("/projects/{n}").into()).collect();
            }
            frame(&mut app, &ctx, vec![]);
            frame(&mut app, &ctx, vec![]);
            let title = if id == "app.preferences" {
                "Preferences"
            } else {
                "Open project"
            };
            let texts = frame(&mut app, &ctx, vec![]);
            assert!(SCREEN.contains(at(&texts, title)));
            click(&mut app, &ctx, pos2(20.0, 700.0));
            assert_eq!(app.window, None);
        }
        app.window = Some(Window::Start);
        app.s.prefs.recent = vec!["/projects/one".into()];
        for _ in 0..2 {
            frame(&mut app, &ctx, vec![]);
        }
        let texts = frame(&mut app, &ctx, vec![]);
        let window = ["New", "Sample", "Open…", "Recent projects", "/projects/one"];
        for text in window {
            at(&texts, text);
        }
        assert_whole(
            texts.iter().filter(|t| window.contains(&t.0.as_str())),
            "start",
        );
        press(&mut app, &ctx, Key::Escape, Modifiers::NONE);
        assert_eq!(app.window, None);
    }
    #[test]
    fn shortcuts_can_be_changed_and_conflicts_are_reported() {
        let (mut app, ctx) = (app(), egui::Context::default());
        press(&mut app, &ctx, Key::Comma, Modifiers::COMMAND);
        let Some(Window::Preferences { listening, .. }) = &mut app.window else {
            panic!("preferences did not open");
        };
        *listening = Some("app.search");
        press(&mut app, &ctx, Key::Z, Modifiers::COMMAND);
        let Some(Window::Preferences { listening, problem }) = &mut app.window else {
            panic!("preferences closed");
        };
        assert!(problem.as_ref().unwrap().contains("Undo"));
        assert_eq!(*listening, None);
        *listening = Some("app.search");
        press(&mut app, &ctx, Key::K, Modifiers::COMMAND);
        assert_eq!(
            app.s.prefs.shortcuts["app.search"], "Cmd+K",
            "{:?}",
            app.window
        );
        press(&mut app, &ctx, Key::Escape, Modifiers::NONE);
        assert_eq!(app.window, None);
        press(&mut app, &ctx, Key::S, Modifiers::NONE);
        assert!(!app.search);
        press(&mut app, &ctx, Key::K, Modifiers::COMMAND);
        assert!(app.search, "{:?} {:?}", ctx.text_edit_focused(), app.toast);
    }
    #[test]
    fn keys_in_a_window_do_not_reach_the_workspace() {
        let (mut app, ctx) = (app(), egui::Context::default());
        frame(&mut app, &ctx, vec![]);
        press(&mut app, &ctx, Key::W, Modifiers::NONE);
        assert_eq!(app.s.schematic.tool, "wire");
        app.s.schematic.tool = "select".into();
        app.window = Some(Window::Start);
        press(&mut app, &ctx, Key::W, Modifiers::NONE);
        assert_eq!(app.s.schematic.tool, "select");
    }
    #[test]
    fn theme_button_is_remembered() {
        let (mut app, ctx) = (app(), egui::Context::default());
        app.s.prefs.light = true;
        frame(&mut app, &ctx, vec![]);
        assert!(!Tokens::get(&ctx).dark);
        assert!(app.store.prefs().light);
    }
    #[test]
    fn search_lists_commands_that_need_parameters() {
        let (mut app, ctx) = (app(), egui::Context::default());
        app.search = true;
        app.query = "place part".into();
        frame(&mut app, &ctx, vec![]);
        let texts = frame(&mut app, &ctx, vec![]);
        assert!(texts.iter().any(|t| t.0.starts_with("Needs parameters")));
        press(&mut app, &ctx, Key::Enter, Modifiers::NONE);
        let notice = app.toast.as_ref().unwrap().0.clone();
        assert!(notice.contains("needs parameters: part, at"), "{notice}");
        let texts = frame(&mut app, &ctx, vec![]);
        let toast = texts.iter().find(|t| t.0 == notice).unwrap();
        assert!(toast.1.height() > 20.0, "one line only: {toast:?}");
        assert_whole([toast], "notice");
    }
    #[test]
    fn required_reads_the_schema() {
        assert_eq!(required(r#"{"required":["path"]}"#), ["path"]);
        assert!(required("{}").is_empty() && required("x").is_empty());
        assert!(runs("project.open") && runs("erc.run") && !runs("schematic.place"));
    }
    #[test]
    fn png_is_written() {
        let path = std::env::temp_dir().join(format!("cc-shot-{}.png", std::process::id()));
        let image = egui::ColorImage::filled([2, 3], egui::Color32::RED);
        write_png(&path, &image).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(&bytes[..4], b"\x89PNG");
    }
}
