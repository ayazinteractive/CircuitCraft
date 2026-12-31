//! The Preferences window.
use super::runs;
use crate::prefs::{self, Prefs};
use crate::state::{AppState, library_folder};
use cc_look::{Tokens, text::t};
use cc_ui::shell::Tone;
use cc_ui::table::{Column, table};
use cc_ui::{dock, forms, shell, tree};
use egui::{RichText, Ui};
use std::path::{Path, PathBuf};

const PAGES: [shell::Page; 4] = [
    shell::Page {
        icon: "settings",
        title: "General",
    },
    shell::Page {
        icon: "library",
        title: "Libraries",
    },
    shell::Page {
        icon: "assistant",
        title: "Assistant",
    },
    shell::Page {
        icon: "keyboard",
        title: "Shortcuts",
    },
];
const LIBRARIES: usize = 1;

/// What the window remembers while it is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    page: usize,
    /// The command whose new key is being recorded.
    pub listening: Option<&'static str>,
    pub problem: Option<String>,
    filter: String,
    folder: String,
}
impl Page {
    pub fn libraries() -> Self {
        Page {
            page: LIBRARIES,
            ..Default::default()
        }
    }
    #[cfg(test)]
    pub fn at(page: usize) -> Self {
        Page {
            page,
            ..Default::default()
        }
    }
    /// `false` when the window was closed. Sets `rebuild` when the libraries must be read again.
    pub fn show(&mut self, ctx: &egui::Context, s: &mut AppState, rebuild: &mut bool) -> bool {
        self.record(ctx, &mut s.prefs);
        let before = self.page;
        let mut page = self.page;
        let open = shell::pages(
            ctx,
            t("Preferences"),
            &PAGES,
            &mut page,
            |ui, page| match page {
                0 => general(ui, &mut s.prefs),
                LIBRARIES => self.folders(ui, s, rebuild),
                2 => assistant(ui, &mut s.prefs),
                _ => self.shortcuts(ui, &mut s.prefs),
            },
        );
        if page != before {
            (self.listening, self.problem) = (None, None);
        }
        self.page = page;
        open
    }
    fn record(&mut self, ctx: &egui::Context, p: &mut Prefs) {
        if let Some(id) = self.listening
            && let Some(key) = prefs::record(ctx)
        {
            self.listening = None;
            if key.logical_key != egui::Key::Escape {
                self.problem = p.set_key(id, Some(key)).err().map(in_use);
            }
        }
    }
    fn folders(&mut self, ui: &mut Ui, s: &mut AppState, rebuild: &mut bool) {
        let index = cc_library::shared();
        if s.libraries.busy() {
            shell::progress(ui, t("Reading the libraries…"));
        } else if let Some(e) = &s.libraries.problem {
            dock::note(ui, Tone::Error, e);
        } else if let Some(x) = index.filter(|x| !x.entries.is_empty()) {
            let (parts, prints) = (x.entries.len(), x.footprints.len());
            let text = format!(
                "{} parts and {} footprints are ready.",
                thousands(parts),
                thousands(prints)
            );
            dock::note(ui, Tone::Good, &text);
            if let Some(first) = x.problems.first() {
                let n = x.problems.len();
                let text = format!("{n} files could not be read. The first: {first}");
                dock::note(ui, Tone::Warning, &text);
            }
        } else {
            let text = "No libraries found. Install KiCad or add a folder below.";
            dock::note(ui, Tone::Plain, text);
        }
        let found = s.libraries.detected.clone().unwrap_or_default();
        let own = s.prefs.folders.clone();
        let note = if self.problem.is_some() { 32.0 } else { 0.0 };
        let room = ui.available_height() - 72.0 - note;
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("folders")
            .max_height(room)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                forms::heading(ui, t("Found on this computer"));
                ui.add_space(4.0);
                let all = both(&found);
                if all.is_empty() {
                    ui.label(dim(ui, "None"));
                }
                for (path, kinds) in all {
                    folder(ui, &path, &kinds);
                }
                forms::heading(ui, t("Added by you"));
                ui.add_space(4.0);
                let all = both(&own);
                if all.is_empty() {
                    ui.label(dim(ui, "None. Add a folder with your own parts below."));
                }
                for (path, kinds) in all {
                    let size = egui::vec2(ui.available_width(), 44.0);
                    let side = egui::Layout::right_to_left(egui::Align::Center);
                    ui.allocate_ui_with_layout(size, side, |ui| {
                        if forms::icon_push(ui, "delete", t("Remove from the list")) {
                            remove = Some(path.clone());
                        }
                        folder(ui, &path, &kinds);
                    });
                }
            });
        if let Some(path) = remove {
            s.prefs.folders.symbols.retain(|p| *p != path);
            s.prefs.folders.footprints.retain(|p| *p != path);
        }
        if let Some(e) = &self.problem {
            dock::note(ui, Tone::Warning, e);
        }
        let entered = forms::text_row(ui, t("Folder"), &mut self.folder)
            && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            let add = forms::push_button(ui, t("Add folder"), true);
            if s.picker.is_some()
                && forms::push_button(ui, t("Browse…"), false)
                && let Some(path) = s.pick(crate::pick::Pick::Folder)
            {
                self.folder = path.to_string_lossy().into_owned();
                self.add(&mut s.prefs, &found);
            }
            if (add || entered) && !self.folder.trim().is_empty() {
                self.add(&mut s.prefs, &found);
            }
            ui.add_enabled_ui(!s.libraries.busy(), |ui| {
                *rebuild |= forms::push_button(ui, t("Read again"), false);
            });
        });
    }
    fn add(&mut self, p: &mut Prefs, found: &cc_library::Folders) {
        let path = PathBuf::from(super::expand_home(self.folder.trim()));
        self.problem = None;
        if both(found)
            .iter()
            .chain(&both(&p.folders))
            .any(|x| x.0 == path)
        {
            self.problem = Some(format!("{} is already in the list.", path.display()));
            return;
        }
        match library_folder(&path) {
            Ok(new) => {
                p.folders.symbols.extend(new.symbols);
                p.folders.footprints.extend(new.footprints);
                self.folder.clear();
            }
            Err(e) => self.problem = Some(e),
        }
    }
    fn shortcuts(&mut self, ui: &mut Ui, p: &mut Prefs) {
        ui.label(dim(ui, "Click a command, then press its new key."));
        forms::search_field(ui, t("Filter commands"), &mut self.filter);
        let words = self.filter.to_lowercase();
        let list: Vec<_> = prefs::ids()
            .filter(|(id, _)| runs(id) || p.key(id).is_some())
            .filter(|(id, label)| {
                format!("{id} {label}")
                    .to_lowercase()
                    .contains(words.trim())
            })
            .collect();
        let rows: Vec<Vec<String>> = list
            .iter()
            .map(|(id, label)| {
                let key = if self.listening == Some(id) {
                    t("Press a key").to_owned()
                } else {
                    shell::keycap(&p.key_text(id))
                };
                vec![(*label).to_owned(), place(id).to_owned(), key]
            })
            .collect();
        let columns =
            [("Command", 3.0), ("Works in", 1.5), ("Key", 1.2)].map(|(title, share)| Column {
                title,
                share,
                number: false,
            });
        let now = list.iter().position(|(id, _)| self.listening == Some(id));
        let note = if self.problem.is_some() { 32.0 } else { 0.0 };
        let room = ui.available_height() - Tokens::CONTROL - Tokens::GAP - note;
        ui.allocate_ui(egui::vec2(ui.available_width(), room), |ui| {
            ui.set_min_height(room);
            if let Some(i) = table(ui, "shortcuts", &columns, &rows, now) {
                self.listening = list.get(i).map(|x| x.0);
                self.problem = None;
            }
        });
        if let Some(e) = &self.problem {
            dock::note(ui, Tone::Warning, e);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            ui.add_enabled_ui(!p.shortcuts.is_empty(), |ui| {
                if forms::push_button(ui, t("Reset all"), false) {
                    p.shortcuts.clear();
                    (self.listening, self.problem) = (None, None);
                }
            });
            let one = self.listening.filter(|id| p.shortcuts.contains_key(*id));
            ui.add_enabled_ui(one.is_some(), |ui| {
                if forms::push_button(ui, t("Reset this one"), false)
                    && let Some(id) = one
                {
                    self.problem = p.set_key(id, None).err().map(in_use);
                    self.listening = None;
                }
            });
        });
    }
}
fn general(ui: &mut Ui, p: &mut Prefs) {
    let mut theme = match (p.system_theme, p.light) {
        (true, _) => 0,
        (_, light) => 1 + usize::from(light),
    };
    let names = [t("System"), t("Dark"), t("Light")];
    if forms::segmented_row(ui, t("Theme"), &names, &mut theme) {
        p.system_theme = theme == 0;
        if theme > 0 {
            p.light = theme == 2;
        }
    }
    forms::heading(ui, t("Panels"));
    forms::check_row(ui, t("Show the left panel"), &mut p.left_dock);
    forms::check_row(ui, t("Show the right panel"), &mut p.right_dock);
    forms::heading(ui, t("Drawing"));
    forms::check_row(
        ui,
        t("Show the grid in the schematic"),
        &mut p.schematic_grid,
    );
    forms::check_row(ui, t("Show the grid on the board"), &mut p.board_grid);
    let push = t("Push other tracks aside while routing");
    forms::check_row(ui, push, &mut p.push);
}
fn assistant(ui: &mut Ui, p: &mut Prefs) {
    let modes = crate::chat::MODES.map(|m| m.0);
    forms::choice_row(ui, t("The assistant may"), &modes, &mut p.permission);
    let text = match p.permission {
        1 => "It changes the project by itself and asks before it overwrites or replaces files.",
        2 => "It does everything without asking, inside the project folder.",
        _ => "It asks before every change.",
    };
    ui.label(dim(ui, text));
}
/// "22,937"
fn thousands(n: usize) -> String {
    match n / 1000 {
        0 => n.to_string(),
        k => format!("{},{:03}", thousands(k), n % 1000),
    }
}
fn dim(ui: &Ui, text: &str) -> RichText {
    RichText::new(text).color(Tokens::get(ui.ctx()).text_dim)
}
/// Every folder once, with what it holds.
fn both(f: &cc_library::Folders) -> Vec<(PathBuf, String)> {
    let mut out: Vec<(PathBuf, String)> = Vec::new();
    for (list, kind) in [(&f.symbols, "Symbols"), (&f.footprints, "Footprints")] {
        for p in list {
            match out.iter_mut().find(|x| x.0 == *p) {
                Some(x) => x.1 = "Symbols and footprints".into(),
                None => out.push((p.clone(), kind.into())),
            }
        }
    }
    out
}
fn folder(ui: &mut Ui, path: &Path, kinds: &str) {
    let title = super::start::short(path);
    let row = tree::Entry {
        icon: "folder",
        title: &title,
        detail: kinds,
        tall: true,
        ..Default::default()
    };
    tree::entry(ui, &row);
}
fn place(id: &str) -> &'static str {
    prefs::workspace(id).map_or("Everywhere", |w| super::WORKSPACES[w])
}
fn in_use(label: &str) -> String {
    format!("That key already belongs to \"{label}\". Change that shortcut first.")
}
