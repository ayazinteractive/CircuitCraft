//! Less common windows, and what the program does beside the project: safety copies, theme, place of the window.
use super::*;
use crate::keep::when;
use cc_ui::{dock, tree};
use egui::{RichText, ScrollArea, Ui, vec2};
use std::sync::mpsc::{Receiver, channel};

/// The crates in the program with their licences, written by `packaging/licences.py`.
const LICENCES: &str = include_str!("licences.txt");

/// Programs that CircuitCraft uses if they are installed.
#[derive(Default)]
pub struct Tools {
    ngspice: Option<Option<String>>,
    asked: Option<Receiver<Option<String>>>,
}
impl Tools {
    /// Looks for them in the background.
    pub fn check(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(cc_spice::version());
            wake.request_repaint();
        });
        (self.ngspice, self.asked) = (None, Some(rx));
    }
    fn poll(&mut self) {
        if let Some(Ok(found)) = self.asked.as_ref().map(Receiver::try_recv) {
            (self.ngspice, self.asked) = (Some(found), None);
        }
    }
    /// Is it installed? `None` while that is not known.
    pub fn ngspice(&self) -> Option<bool> {
        self.ngspice.as_ref().map(Option::is_some)
    }
}

impl App {
    /// Called every frame, before the interface is drawn.
    pub fn surroundings(&mut self, ctx: &egui::Context) {
        self.tools.poll();
        self.theme_of_the_system(ctx);
        self.place(ctx);
        let dropped = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
        if let Some(file) = dropped.first() {
            self.dropped(file.path());
        }
        if self.s.work.is_some() {
            self.keep.copy_now(&self.s);
        }
        let now = ctx.input(|i| i.time);
        let (problem, wait) = self.keep.watch(&mut self.s, now);
        if let Some(e) = problem {
            self.s.warn(e);
            self.s.action = Some(("Save", "project.save"));
        }
        if let Some(seconds) = wait {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(seconds.max(0.1)));
        }
    }
    pub fn dropped(&mut self, path: &std::path::Path) {
        let kind = path.extension().and_then(|e| e.to_str());
        let ours = ["ccraft", "kicad_pro", "kicad_sch", "kicad_pcb"];
        if kind.is_some_and(|k| ours.contains(&k)) || path.join("project.ccraft").is_file() {
            self.go_on(Next::Open(path.to_string_lossy().into_owned()), None);
        } else {
            let name = path.file_name().unwrap_or(path.as_os_str());
            self.s.warn(format!(
                "{} is not a project. Drop a CircuitCraft project folder or a KiCad project here.",
                name.display()
            ));
        }
    }
    fn theme_of_the_system(&mut self, ctx: &egui::Context) {
        let p = &mut self.s.prefs;
        if p.light != self.light {
            p.system_theme = false;
        } else if let Some(theme) = ctx.system_theme().filter(|_| p.system_theme) {
            p.light = theme == egui::Theme::Light;
        }
        self.light = p.light;
    }
    /// Remembers where the window is once it stands still.
    fn place(&mut self, ctx: &egui::Context) {
        let (view, now) = ctx.input(|i| (i.viewport().clone(), i.time));
        let Some(inner) = view.inner_rect else { return };
        if self.frames < 30 && self.screenshot.is_none() {
            self.frames += 1;
            // The screen it was on may be gone.
            if self.frames == 30 && view.monitor_size.is_none() {
                let at = egui::ViewportCommand::OuterPosition(egui::pos2(60.0, 60.0));
                ctx.send_viewport_cmd(at);
            }
        }
        let full = view.fullscreen == Some(true) || view.minimized == Some(true);
        let maximized = view.maximized == Some(true);
        if full || maximized {
            self.s.prefs.maximized |= maximized;
            return;
        }
        let at = view.outer_rect.map_or(egui::Pos2::ZERO, |r| r.min);
        let rect = [at.x, at.y, inner.width(), inner.height()].map(f32::round);
        if self.rests.0 != rect {
            self.rests = (rect, now);
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        } else if now - self.rests.1 > 0.9 {
            let [x, y, w, h] = rect;
            let p = &mut self.s.prefs;
            p.maximized = false;
            p.size = Some([w, h]);
            p.place = view.outer_rect.map(|_| [x, y]);
        }
    }
    /// The window closes. macOS can quit without asking: then the unsaved work is offered at the next start.
    pub fn leave(&mut self) {
        self.s.stop_work();
        if self.unsaved() {
            if let Err(e) = self.keep.copy_last(&self.s) {
                eprintln!("The unsaved work was not kept: {e}");
            }
        } else {
            self.keep.end();
        }
        let _ = self.store.sync(&self.s.prefs);
    }

    /// Opens a copy as unsaved work of the project it came from. Nothing in that project's folder changes.
    pub fn bring_back(&mut self, copy: &Copy) -> bool {
        let drafts = copy.drafts();
        let place = drafts.is_err().then(|| copy.save_drafts());
        if let (Err(e), Some(Err(why))) = (&drafts, &place) {
            self.s.fail(format!(
                "Nothing was restored: the parts of the Library in this copy cannot be read ({e}), and their file could \
                 not be kept: {why}"
            ));
            return false;
        }
        let done = self.s.open_copy(&copy.project());
        if done {
            // Work on a project that another window has open is saved somewhere else.
            self.s.path.clone_from(&copy.about.path);
            self.s.settle();
            // Perhaps only a part was being edited.
            let saved = copy.about.path.as_deref().map(cc_model::io::load);
            if !matches!(saved, Some(Ok(p)) if p == **self.s.session.project()) {
                self.s.saved_revision = u64::MAX;
            }
            self.s.notice = Some(format!(
                "{} from {} is open. Save it to keep it.",
                copy.about.name,
                when(copy.about.time)
            ));
            self.s.action = Some(("Save", "project.save"));
            match drafts {
                Ok(drafts) if !drafts.is_empty() => {
                    library::restore(&mut self.s, drafts);
                    // The parts are saved there first.
                    self.s.action = None;
                    self.workspace = LIBRARY;
                }
                Ok(_) => {}
                Err(e) => self.s.fail(format!(
                    "The project is open, but the unsaved parts of the Library could not be read: {e}. They are kept in {}",
                    place.and_then(Result::ok).unwrap_or_default().display()
                )),
            }
        }
        done
    }
    pub fn open_example(&mut self, n: usize) -> bool {
        let Some(example) = examples::ALL.get(n) else {
            return false;
        };
        let dir = std::env::temp_dir().join(format!("circuitcraft-{}", keep::now()));
        let done = match example.unpack(&dir) {
            Ok(()) => self.s.open_copy(&dir),
            Err(e) => {
                self.s.fail(format!("The example was not opened: {e}"));
                false
            }
        };
        let _ = std::fs::remove_dir_all(&dir);
        if done {
            (self.workspace, self.tab) = (example.workspace, 0);
        }
        done
    }
    /// Asks what to do with the work that a crash left behind. `false` when there is nothing left to ask.
    pub fn recover(&mut self, ctx: &egui::Context) -> bool {
        let Some(c) = self.crashed.first() else {
            return false;
        };
        let about = &c.copy.about;
        let title = format!("Restore the unsaved work on \"{}\"?", about.name);
        let mut text = format!(
            "CircuitCraft ended before it was saved. This copy is from {} ({}). The saved project is not changed until \
             you save.",
            when(about.time),
            about.detail
        );
        if let Some(log) = &about.log {
            text += &format!(
                "\n\nWhat went wrong is written in {}. It was not sent anywhere.",
                start::short(log)
            );
        }
        let answers = ["Later", "Discard", "Restore"];
        let Some(answer) = cc_ui::shell::confirm(ctx, &title, &text, &answers) else {
            return true;
        };
        let c = self.crashed.remove(0);
        match answer {
            1 => c.discard(),
            2 if self.bring_back(&c.copy) => {
                self.keep.adopt(c);
                // The others are offered at the next start.
                self.crashed.clear();
                return false;
            }
            _ => {}
        }
        if self.crashed.is_empty() && self.s.path.is_none() {
            self.command("app.home");
        }
        !self.crashed.is_empty()
    }
    /// Asks, then goes back to the files on disk.
    pub fn revert(&mut self, ctx: &egui::Context) -> bool {
        let name = &self.s.session.project().name;
        let title = format!("Go back to the saved \"{name}\"?");
        let text = "The changes since then leave the project. They stay under Earlier saves.";
        let Some(answer) = cc_ui::shell::confirm(ctx, &title, text, &["Cancel", "Revert"]) else {
            return true;
        };
        if let (1, Some(path)) = (answer, self.s.path.clone()) {
            let work = self.s.session.project().clone();
            if let Err(e) = self.keep.remember_now(&work, &path) {
                self.s.fail(format!(
                    "Nothing was reverted, because the changes could not be kept under Earlier saves: {e}"
                ));
                return false;
            }
            let before = std::mem::replace(&mut self.s.saved_revision, self.s.session.revision());
            // Drafts of parts are not the project's changes.
            let drafts = library::take_drafts(&mut self.s);
            if !self.open_project(&path) {
                self.s.saved_revision = before;
            }
            library::restore(&mut self.s, drafts);
        }
        false
    }
}

fn dim(ui: &Ui, text: impl Into<String>) -> RichText {
    RichText::new(text).color(Tokens::get(ui.ctx()).text_dim)
}
/// A list that scrolls in a window.
fn list(ui: &mut Ui, height: f32, body: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical()
        .id_salt("list")
        .max_height(height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            body(ui);
        });
}
pub fn earlier(ctx: &egui::Context, all: &[Copy]) -> (bool, Option<Copy>) {
    let mut chosen = None;
    let open = cc_ui::shell::window(ctx, "undo", t("Earlier saves"), 520.0, |ui| {
        let text = if all.is_empty() {
            "The last 20 saves of a project are kept on this computer. This one has none yet."
        } else {
            "Click one to open it. The project on disk stays as it is until you save."
        };
        ui.label(dim(ui, text));
        list(ui, 360.0, |ui| {
            for copy in all {
                let detail = format!("{}, {}", when(copy.about.time), copy.about.detail);
                let row = tree::Entry {
                    icon: "save",
                    title: &copy.about.name,
                    detail: &detail,
                    tall: true,
                    ..Default::default()
                };
                if tree::entry(ui, &row).clicked() {
                    chosen = Some(copy.clone());
                }
            }
        });
    });
    (open && chosen.is_none(), chosen)
}
pub fn messages(ctx: &egui::Context, all: &[(u64, Tone, String)]) -> bool {
    cc_ui::shell::window(ctx, "info", t("Messages"), 640.0, |ui| {
        if all.is_empty() {
            ui.label(dim(
                ui,
                "Nothing has been reported since the program started.",
            ));
        }
        list(ui, 420.0, |ui| {
            for (time, tone, text) in all.iter().rev() {
                dock::note(ui, *tone, text);
                ui.horizontal(|ui| {
                    ui.add_space(34.0);
                    ui.label(dim(ui, when(*time)).size(Tokens::SMALL));
                });
                ui.add_space(6.0);
            }
        });
    })
}
pub fn shortcuts(ctx: &egui::Context, p: &prefs::Prefs) -> bool {
    const HAND: [(&str, &str); 5] = [
        ("Zoom", "Wheel or pinch"),
        ("Move the view", "Middle button or two fingers"),
        ("Select several", "Drag a frame, or Shift+click"),
        ("Menu of a thing", "Right-click"),
        ("Leave a tool", "Esc"),
    ];
    let line = |ui: &mut Ui, label: &str, key: &str| {
        let tk = Tokens::get(ui.ctx());
        let (rect, r) =
            ui.allocate_exact_size(vec2(ui.available_width(), 22.0), egui::Sense::hover());
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{label}: {key}"))
        });
        let font = cc_look::fonts::body();
        let (left, right) = (egui::Align2::LEFT_CENTER, egui::Align2::RIGHT_CENTER);
        let paint = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        paint.text(rect.left_center(), left, label, font.clone(), tk.text);
        paint.text(rect.right_center(), right, key, font, tk.text_dim);
    };
    cc_ui::shell::window(ctx, "keyboard", t("Keyboard shortcuts"), 860.0, |ui| {
        ui.label(dim(ui, "Change them under Preferences, Shortcuts."));
        ui.spacing_mut().item_spacing.x = 28.0;
        ui.columns(3, |columns| {
            for (place, ui) in [None, Some(0), Some(1)].into_iter().zip(columns) {
                ui.spacing_mut().item_spacing.y = 0.0;
                forms::heading(ui, place.map_or("Everywhere", |w| WORKSPACES[w]));
                ui.add_space(4.0);
                for (id, label) in prefs::ids().filter(|c| prefs::workspace(c.0) == place) {
                    let key = p.key_text(id);
                    if !key.is_empty() {
                        line(ui, label, &cc_ui::shell::keycap(&key));
                    }
                }
                if place.is_none() {
                    forms::heading(ui, t("Mouse and trackpad"));
                    ui.add_space(4.0);
                    for (label, how) in HAND {
                        line(ui, label, how);
                    }
                }
            }
        });
    })
}
pub fn about(
    ctx: &egui::Context,
    filter: &mut String,
    tools: &Tools,
    logs: Option<PathBuf>,
) -> bool {
    cc_ui::shell::window(ctx, "info", t("About CircuitCraft"), 560.0, |ui| {
        ui.horizontal(|ui| {
            let id = egui::Id::unique("cc_app_icon");
            let kept = ui.data(|d| d.get_temp::<egui::TextureHandle>(id));
            let icon = kept.unwrap_or_else(|| {
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [128; 2],
                    &cc_look::app_icon::rgba(128),
                );
                let new = ui.ctx().load_texture("app_icon", image, Default::default());
                ui.data_mut(|d| d.insert_temp(id, new.clone()));
                new
            });
            ui.add(
                egui::Image::new(&icon)
                    .fit_to_exact_size(vec2(64.0, 64.0))
                    .alt_text("CircuitCraft"),
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let font = cc_look::fonts::semibold(ui.ctx(), Tokens::TITLE);
                ui.label(RichText::new("CircuitCraft").font(font));
                ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                ui.label(dim(
                    ui,
                    "Free software under the MIT or the Apache 2.0 license.",
                ));
            });
        });
        ui.add_space(4.0);
        let ngspice = match &tools.ngspice {
            Some(Some(v)) => v,
            Some(None) => "not found",
            None => "looking for it…",
        };
        forms::info_row(ui, "ngspice", ngspice);
        if let Some(logs) = logs {
            forms::info_row(ui, "Crash logs", &logs.display().to_string());
        }
        let source = "github.com/ayazinteractive/CircuitCraft";
        forms::info_row(ui, "Source", source);
        forms::heading(ui, t("Built with these open source crates"));
        forms::search_field(ui, t("Filter crates and licenses"), filter);
        let words = filter.to_lowercase();
        list(ui, 220.0, |ui| {
            let found = LICENCES
                .lines()
                .filter(|l| l.to_lowercase().contains(&words));
            for (name, licence) in found.filter_map(|l| l.split_once('\t')) {
                let row = tree::Entry {
                    icon: "library",
                    title: name,
                    detail: licence,
                    ..Default::default()
                };
                tree::entry(ui, &row);
            }
        });
        ui.label(dim(
            ui,
            "The texts of the licenses are in THIRD-PARTY.txt, which comes with the program.",
        ));
    })
}

#[cfg(test)]
mod tests {
    use super::super::drive::User;
    use super::*;

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("cc-more-{name}-{}", std::process::id()))
    }
    fn user(dir: &std::path::Path) -> User {
        let mut u = User::new(cc_model::samples::divider());
        u.app.keep = Keep::new(Some(dir.join("kept")));
        u.app.s.claims = keep::Claims::new(Some(dir.join("kept")));
        u
    }
    fn edit(u: &mut User, width: i64) {
        let size = json!({"width": width, "height": 50_000_000});
        u.app.s.run("board.outline", size).unwrap();
        u.wait(0.1);
    }
    /// The project apart from what is worked out from it.
    fn text(u: &User) -> String {
        serde_json::to_string(&**u.app.s.session.project()).unwrap()
    }
    #[test]
    fn a_crash_is_offered_and_restored_without_touching_the_files() {
        let dir = folder("crash");
        let mut u = user(&dir);
        u.app.s.path = Some(dir.join("work"));
        u.app.s.save();
        edit(&mut u, 61_000_000);
        let lost = text(&u);
        u.app.keep.copy_now(&u.app.s);
        u.app.keep.wait();
        // The program is gone: nobody calls `leave`.
        drop(u);
        let mut u = user(&dir);
        u.app.crashed = u.app.keep.crashed();
        u.app.window = Some(Window::Recover);
        u.wait(0.3);
        u.shot("recover");
        u.click_text("Restore");
        u.wait(0.3);
        assert_eq!(text(&u), lost, "{}", u.notice());
        assert!(u.app.s.dirty() && u.app.window.is_none());
        assert_eq!(u.app.s.path, Some(dir.join("work")));
        assert!(u.app.s.prefs.recent.is_empty());
        let saved = cc_model::io::load(&dir.join("work")).unwrap();
        assert_ne!(saved, **u.app.s.session.project());
        // Quitting without an answer keeps it for the next start; after a save there is nothing left.
        u.app.leave();
        drop(u);
        let mut u = user(&dir);
        u.app.crashed = u.app.keep.crashed();
        assert_eq!(u.app.crashed.len(), 1);
        u.app.window = Some(Window::Recover);
        u.wait(0.3);
        u.press(egui::Key::Enter);
        u.app.s.save();
        u.wait(0.3);
        u.app.leave();
        assert!(user(&dir).app.keep.crashed().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_part_draft_survives_a_crash_and_is_asked_about_once() {
        let dir = folder("draft");
        let mut u = user(&dir);
        u.app.s.path = Some(dir.join("work"));
        u.app.s.save();
        u.app.workspace = LIBRARY;
        u.wait(0.1);
        u.app.action("part.pin");
        u.wait(0.1);
        let lost = library::unsaved(&u.app.s);
        assert!(lost.len() == 1 && !u.app.s.dirty());
        u.app.keep.copy_now(&u.app.s);
        u.app.keep.wait();
        drop(u);
        let mut u = user(&dir);
        u.app.crashed = u.app.keep.crashed();
        u.app.window = Some(Window::Recover);
        u.wait(0.3);
        u.shot("recover-draft");
        u.click_text("Restore");
        u.wait(0.3);
        assert_eq!(library::unsaved(&u.app.s), lost, "{}", u.notice());
        assert!(!u.app.s.dirty() && u.app.workspace == LIBRARY);
        // Closing: "Save" puts the part into the project and saves that.
        u.app.go_on(Next::Close, None);
        u.wait(0.3);
        u.shot("close-draft");
        u.click_text("Save");
        u.wait(0.3);
        assert!(!u.app.unsaved() && u.app.window.is_none(), "{}", u.notice());
        let saved = cc_model::io::load(&dir.join("work")).unwrap();
        assert!(saved.parts.values().any(|p| *p == lost[0]));
        u.app.leave();
        assert!(user(&dir).app.keep.crashed().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn drafts_that_cannot_be_read_are_kept() {
        let dir = folder("unread");
        let mut u = user(&dir);
        u.app.workspace = LIBRARY;
        u.wait(0.1);
        u.app.action("part.pin");
        u.wait(0.1);
        u.app.keep.copy_now(&u.app.s);
        u.app.keep.wait();
        drop(u);
        let mut u = user(&dir);
        u.app.crashed = u.app.keep.crashed();
        let file = u.app.crashed[0].copy.dir.join("drafts.json");
        std::fs::write(file, "[{\"part\": 7").unwrap();
        u.app.window = Some(Window::Recover);
        u.wait(0.3);
        u.click_text("Restore");
        u.wait(0.3);
        assert!(u.notice().contains("They are kept in"), "{}", u.notice());
        u.app.s.saved_revision = u.app.s.session.revision();
        u.wait(0.3);
        u.app.leave();
        let left = std::fs::read_dir(dir.join("kept/unread")).unwrap();
        let left: Vec<_> = left.flatten().map(|e| e.path()).collect();
        assert_eq!(std::fs::read_to_string(&left[0]).unwrap(), "[{\"part\": 7");
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn revert_and_earlier_saves() {
        let dir = folder("revert");
        let mut u = user(&dir);
        u.app.command("app.revert");
        u.wait(0.1);
        assert!(u.notice().contains("never saved"));
        u.app.s.path = Some(dir.join("work"));
        u.app.s.save();
        u.wait(0.1);
        let first = text(&u);
        edit(&mut u, 61_000_000);
        let second = text(&u);
        u.app.command("app.revert");
        u.wait(0.3);
        u.shot("revert");
        u.click_text("Revert");
        u.wait(0.3);
        assert!(text(&u) == first && !u.app.s.dirty(), "{}", u.notice());
        // What was reverted is still there.
        u.app.command("app.earlier");
        u.wait(0.3);
        u.shot("earlier");
        let Some(Window::Earlier(all)) = &u.app.window else {
            panic!("{:?}", u.app.window);
        };
        assert_eq!(all.len(), 2);
        let newest = all[0].clone();
        u.app.go_on(Next::Earlier(newest), None);
        assert!(text(&u) == second && u.app.s.dirty());
        assert_eq!(u.app.s.path, Some(dir.join("work")));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn discarded_changes_stay_unsaved_if_the_next_step_fails() {
        let dir = folder("discard");
        let mut u = user(&dir);
        u.app.s.path = Some(dir.join("work"));
        u.app.s.save();
        edit(&mut u, 61_000_000);
        let work = text(&u);
        u.app.keep.copy_now(&u.app.s);
        let gone = dir.join("gone").to_string_lossy().into_owned();
        u.app.go_on(Next::Open(gone), None);
        u.wait(0.3);
        u.click_text("Discard changes");
        u.wait(0.3);
        assert!(u.app.s.dirty() && text(&u) == work, "{}", u.notice());
        // Gone without a goodbye: the copy is still there.
        u.app.keep.wait();
        drop(u);
        let mut u = user(&dir);
        assert_eq!(u.app.keep.crashed().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn revert_keeps_the_changes_or_does_nothing() {
        let dir = folder("keepless");
        let mut u = user(&dir);
        u.app.s.path = Some(dir.join("work"));
        u.app.s.save();
        u.wait(0.1);
        u.app.keep.wait();
        edit(&mut u, 61_000_000);
        let work = text(&u);
        // A file where the folder has to be stands for a full disk.
        std::fs::remove_dir_all(dir.join("kept/history")).unwrap();
        std::fs::write(dir.join("kept/history"), "").unwrap();
        u.app.command("app.revert");
        u.wait(0.3);
        u.click_text("Revert");
        u.wait(0.3);
        assert!(u.app.s.dirty() && text(&u) == work);
        assert!(
            u.notice().contains("Nothing was reverted"),
            "{}",
            u.notice()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// With ngspice hundreds of runs, which take far longer than quitting may.
    #[test]
    fn quitting_ends_a_simulation() {
        let mut u = User::new(cc_model::samples::divider());
        let ask = json!({"analysis": "Op", "runs": 500, "measure": [{"name": "o", "kind": "value", "signal": "v(out)"}]});
        let cmds = vec![("sim.monte_carlo".to_string(), ask)];
        let access = Default::default();
        u.app
            .s
            .start("x", cmds, false, access, crate::state::Done::Sim);
        std::thread::sleep(std::time::Duration::from_millis(100));
        u.app.leave();
        assert!(u.app.s.work.is_none());
    }
    #[test]
    fn a_copy_leaves_the_project_where_it_is() {
        let mut u = User::new(cc_model::samples::divider());
        fn to(_: crate::pick::Pick, _: &std::path::Path) -> Option<PathBuf> {
            Some(folder("copy").join("b"))
        }
        u.app.s.picker = Some(to);
        u.app.s.path = Some(folder("copy").join("a"));
        edit(&mut u, 61_000_000);
        u.app.command("app.save_copy");
        u.wait(0.1);
        assert!(
            folder("copy").join("b/project.ccraft").exists(),
            "{}",
            u.notice()
        );
        assert!(!folder("copy").join("a").exists());
        assert!(u.app.s.dirty() && u.app.s.path == Some(folder("copy").join("a")));
        // The same project in another window is not opened twice.
        let claims = || keep::Claims::new(Some(folder("copy").join("kept")));
        let other = claims().get(&folder("copy").join("b")).unwrap();
        u.app.s.claims = claims();
        u.app.s.saved_revision = u.app.s.session.revision();
        u.app.dropped(&folder("copy").join("b/project.ccraft"));
        u.wait(0.1);
        assert!(
            u.notice().contains("another CircuitCraft window"),
            "{}",
            u.notice()
        );
        drop(other);
        u.app.dropped(&folder("copy").join("b"));
        assert_eq!(u.app.s.path, Some(folder("copy").join("b")));
        u.app.dropped(std::path::Path::new("/x/photo.png"));
        u.wait(0.1);
        assert!(u.notice().starts_with("photo.png is not a project"));
        std::fs::remove_dir_all(folder("copy")).unwrap();
    }
    #[test]
    fn examples_windows_and_messages() {
        let mut u = User::new(cc_model::samples::divider());
        u.app.command("app.home");
        u.wait(0.3);
        for (n, x) in examples::ALL.iter().enumerate() {
            u.click_text(x.title);
            u.wait(0.3);
            assert_eq!(u.app.s.session.project().name, x.title, "{}", u.notice());
            assert!(!u.app.s.dirty() && u.app.s.path.is_none() && u.app.window.is_none());
            u.shot(&format!("example{n}"));
            u.app.command("app.home");
            u.wait(0.3);
        }
        u.shot("start");
        u.press(egui::Key::Escape);
        u.app.s.fail("Export failed: the disk is full");
        u.wait(0.2);
        u.shot("error");
        // An error is still there when information would be gone, and can be read again.
        u.wait(8.0);
        assert!(!u.notice().is_empty());
        u.wait(6.0);
        assert!(u.notice().is_empty());
        for (id, sees) in [
            ("app.messages", "Export failed: the disk is full"),
            ("app.shortcuts", "Keyboard shortcuts"),
            ("app.about", "Built with these open source crates"),
        ] {
            u.app.command(id);
            u.wait(0.3);
            u.see(sees);
            u.shot(id);
            u.press(egui::Key::Escape);
            assert_eq!(u.app.window, None);
        }
    }
    /// Every crate from outside that `Cargo.lock` names is on the list.
    #[test]
    fn the_licences_are_up_to_date() {
        let lock = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock");
        let lock = std::fs::read_to_string(lock).unwrap();
        let mut want = Vec::new();
        for p in lock
            .split("[[package]]")
            .filter(|p| p.contains("\nsource = "))
        {
            let field = |k: &str| {
                let rest = p.split_once(&format!("\n{k} = \"")).unwrap().1;
                rest.split_once('"').unwrap().0.to_owned()
            };
            want.push(format!("{} {}", field("name"), field("version")));
        }
        let mut have: Vec<_> = super::LICENCES
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .map(|l| l.0.to_owned())
            .collect();
        want.sort();
        have.sort();
        assert_eq!(have, want, "run packaging/licences.py");
    }
}
