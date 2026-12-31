use crate::state::AppState;
use crate::{chat, pcb, schematic, simulate};
use cc_look::Tokens;
use eframe::icon_data::IconDataExt as _;
use egui::{Frame, Key, KeyboardShortcut, Modifiers, Panel};
use serde_json::json;
use std::path::PathBuf;

const WORKSPACES: [&str; 3] = ["Schematic", "PCB", "Simulate"];
const NOTICE_SECONDS: f64 = 4.0;

struct App {
    s: AppState,
    workspace: usize,
    tab: usize,
    search: bool,
    query: String,
    /// The visible notice and the time it closes.
    toast: Option<(String, f64)>,
    screenshot: Option<PathBuf>,
    frames: u32,
}

pub fn run() -> Result<(), String> {
    let workspace = match std::env::var("CIRCUITCRAFT_WORKSPACE").as_deref() {
        Ok("pcb") => 1,
        Ok("simulate") => 2,
        _ => 0,
    };
    let light = std::env::var("CIRCUITCRAFT_THEME").as_deref() == Ok("light");
    let screenshot = std::env::var_os("CIRCUITCRAFT_SCREENSHOT").map(PathBuf::from);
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
            theme(light).apply(&cc.egui_ctx);
            let session = cc_engine::Session::new(cc_model::samples::divider());
            let mut s = AppState::new(session);
            s.chat.open = std::env::var_os("CIRCUITCRAFT_CHAT").is_some();
            Ok(Box::new(App {
                s,
                workspace,
                tab: 0,
                search: false,
                query: String::new(),
                toast: None,
                screenshot,
                frames: 0,
            }))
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

/// A command whose schema has no required field runs without parameters.
fn needs_params(input: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(input)
        .ok()
        .and_then(|v| v.get("required")?.as_array().map(|r| !r.is_empty()))
        .unwrap_or(false)
}

impl App {
    /// With unsaved changes, the first close request warns; a second one at the same revision closes.
    fn guard_close(&mut self, ctx: &egui::Context) {
        let id = egui::Id::unique("cc_close_warned");
        let now = self.s.session.revision();
        if !ctx.input(|i| i.viewport().close_requested())
            || !self.s.dirty()
            || ctx.data(|d| d.get_temp::<u64>(id)) == Some(now)
        {
            return;
        }
        ctx.data_mut(|d| d.insert_temp(id, now));
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        self.s.notice = Some(
            "You have unsaved changes. Press Cmd+S to save; closing again discards them.".into(),
        );
    }

    fn command(&mut self, id: &str) {
        match id {
            "project.save" => self.s.save(),
            "project.new" | "project.sample" => {
                if self.s.dirty() {
                    self.s.notice = Some("Save the project first (Cmd+S).".into());
                } else if self.s.run(id, json!({})).is_some() {
                    self.s.path = None;
                    self.s.saved_revision = self.s.session.revision();
                }
            }
            "route.auto" => {
                pcb::action(&mut self.s, id);
            }
            "sim.run" => {
                simulate::action(&mut self.s, id);
            }
            _ => {
                self.s.run(id, json!({}));
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::S)))
        {
            self.s.save();
        }
        if ctx.text_edit_focused() || self.search {
            return;
        }
        let redo = KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
        let undo = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
        // The Shift variant goes first: egui also matches Cmd+Z while Shift is held.
        if ctx.input_mut(|i| i.consume_shortcut(&redo)) {
            self.command("edit.redo");
        } else if ctx.input_mut(|i| i.consume_shortcut(&undo)) {
            self.command("edit.undo");
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::S)) {
            self.search = true;
            self.query.clear();
        }
    }

    fn bars(&mut self, ui: &mut egui::Ui) {
        let title = self.s.session.project().name.clone();
        let hit = cc_ui::shell::app_bar(
            ui,
            &title,
            self.s.dirty(),
            self.s.session.can_undo(),
            self.s.session.can_redo(),
        );
        match hit.as_deref() {
            Some("home") => self.search = true,
            Some("save") => self.s.save(),
            Some("undo") => self.command("edit.undo"),
            Some("redo") => self.command("edit.redo"),
            Some("assistant") => self.s.chat.open = !self.s.chat.open,
            Some("theme") => theme(Tokens::get(ui.ctx()).dark).apply(ui.ctx()),
            _ => {}
        }
        let tabs = match self.workspace {
            0 => schematic::tabs(&self.s),
            1 => pcb::tabs(&self.s),
            _ => simulate::tabs(&self.s),
        };
        let before = self.workspace;
        let hit = cc_ui::shell::ribbon(ui, &WORKSPACES, &mut self.workspace, &tabs, &mut self.tab);
        if self.workspace != before {
            self.tab = 0;
        } else if let Some(id) = hit {
            let handled = match self.workspace {
                0 => schematic::action(&mut self.s, &id),
                1 => pcb::action(&mut self.s, &id),
                _ => simulate::action(&mut self.s, &id),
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
        let items: Vec<_> = cc_engine::commands()
            .iter()
            .filter(|c| c.id == "project.save" || !needs_params(c.input))
            .map(|c| {
                (
                    c.id.to_owned(),
                    c.label.to_owned(),
                    c.shortcut.unwrap_or_default().to_owned(),
                )
            })
            .collect();
        if let Some(id) =
            cc_ui::shell::command_search(ctx, &mut self.search, &mut self.query, &items)
        {
            self.search = false;
            self.command(&id);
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
            self.toast = Some((text, now + NOTICE_SECONDS));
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
            .show(ctx, |ui| {
                Frame::popup(ui.style())
                    .fill(t.panel_header)
                    .stroke(egui::Stroke::new(1.0, t.border))
                    .show(ui, |ui| ui.colored_label(t.text, text));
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

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.shortcuts(&ctx);
        self.s.poll_work();
        chat::poll(&ctx, &mut self.s);
        self.guard_close(&ctx);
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
                _ => simulate::show(ui, &mut self.s),
            });
        self.search(&ctx);
        self.work(&ctx);
        self.toast(&ctx);
        self.capture(&ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn needs_params_reads_required() {
        assert!(needs_params(r#"{"required":["path"]}"#));
        assert!(!needs_params(r#"{"required":[]}"#));
        assert!(!needs_params("{}"));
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
