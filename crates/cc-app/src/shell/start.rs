//! The start page.
use cc_look::{Tokens, fonts, text::t};
use cc_ui::{dock, forms, tree};
use egui::{Align, Frame, Layout, RichText, Ui};

pub enum Event {
    Command(&'static str),
    Open(String),
    /// The number of an example.
    Example(usize),
    /// The folders of the part libraries.
    Folders,
    /// Look again for what is missing.
    Check,
    /// Back to the project that is open.
    Back,
}
/// Is it installed? `None` while that is not known.
#[derive(Clone, Copy, Default)]
pub struct Setup {
    pub libraries: Option<bool>,
    pub ngspice: Option<bool>,
}
/// `recent`: folders and whether they still exist. `current` is the project that is open.
pub fn show(ui: &mut Ui, recent: &[(String, bool)], current: &str, setup: &Setup) -> Option<Event> {
    let tk = Tokens::get(ui.ctx());
    let mut event = None;
    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(tk.app_bar))
        .show(ui, |ui| {
            let full = ui.max_rect();
            let width = 860.0_f32.min(full.width() - 48.0);
            let mut column = full;
            column.min.x = full.center().x - width / 2.0;
            column.max.x = full.center().x + width / 2.0;
            column.min.y += (full.height() * 0.07).min(96.0);
            // Room for the hover marks of the rows, which are wider than the text.
            let area = egui::UiBuilder::new().max_rect(column.expand2(egui::vec2(12.0, 0.0)));
            let page = |ui: &mut Ui| {
                ui.spacing_mut().item_spacing = egui::vec2(Tokens::GAP, 0.0);
                let font = fonts::semibold(ui.ctx(), Tokens::TITLE);
                ui.label(RichText::new("CircuitCraft").font(font).color(tk.text));
                ui.add_space(4.0);
                let about = t("Schematic, simulation and board in one project.");
                ui.label(RichText::new(about).color(tk.text_dim));
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    for (i, (id, label)) in
                        [("project.new", "New project"), ("project.open", "Open…")]
                            .into_iter()
                            .enumerate()
                    {
                        let button = ui.scope(|ui| forms::push_button(ui, t(label), i == 0));
                        if id == "project.open" {
                            let text = t("A CircuitCraft or KiCad project");
                            button.response.on_hover_text(text);
                        }
                        if button.inner {
                            event = Some(Event::Command(id));
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let back = format!("Back to {current}");
                        if forms::push_button(ui, &back, false) {
                            event = Some(Event::Back);
                        }
                    });
                });
                ui.add_space(20.0);
                if let Some(e) = missing(ui, setup) {
                    event = Some(e);
                }
                let wide = ui.available_width() >= 640.0;
                let (mut left, mut right) = (None, None);
                let mut recents = |ui: &mut Ui| {
                    list(ui, "Recent projects", |ui| {
                        if recent.is_empty() {
                            let text = t("Projects you save or open appear here.");
                            Frame::NONE
                                .inner_margin(egui::Margin::symmetric(16, 10))
                                .show(ui, |ui| ui.label(RichText::new(text).color(tk.text_dim)));
                        }
                        for (path, exists) in recent {
                            if project(ui, path, *exists) {
                                left = Some(Event::Open(path.clone()));
                            }
                        }
                    });
                };
                let mut examples = |ui: &mut Ui| {
                    list(ui, "Examples", |ui| {
                        for (n, x) in super::examples::ALL.iter().enumerate() {
                            let row = tree::Entry {
                                icon: x.icon,
                                title: x.title,
                                detail: x.detail,
                                tall: true,
                                ..Default::default()
                            };
                            if tree::entry(ui, &row).clicked() {
                                right = Some(Event::Example(n));
                            }
                        }
                    });
                };
                if wide {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    ui.columns(2, |c| {
                        recents(&mut c[0]);
                        examples(&mut c[1]);
                    });
                } else {
                    recents(ui);
                    ui.add_space(8.0);
                    examples(ui);
                }
                ui.add_space(20.0);
                event = left.or(right).or(event.take());
            };
            ui.scope_builder(area, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let margin = egui::Margin::symmetric(12, 0);
                        Frame::NONE.inner_margin(margin).show(ui, page);
                    });
            });
        });
    event
}
/// Entries in a card below their title.
fn list(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    let tk = Tokens::get(ui.ctx());
    dock::card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let font = fonts::semibold(ui.ctx(), Tokens::HEADING);
        Frame::NONE
            .inner_margin(egui::Margin {
                left: 16,
                right: 16,
                top: 14,
                bottom: 8,
            })
            .show(ui, |ui| {
                ui.label(RichText::new(t(title)).font(font).color(tk.text));
            });
        body(ui);
        ui.add_space(8.0);
    });
}
/// What is not installed, what that means and how to get it.
fn missing(ui: &mut Ui, setup: &Setup) -> Option<Event> {
    let parts = "Common parts are built in. Thousands more come with KiCad, free from kicad.org.";
    let sim = format!(
        "ngspice was not found, so circuits cannot be simulated. {}",
        cc_spice::install()
    );
    let lines = [(setup.libraries, parts), (setup.ngspice, &*sim)];
    let gone = |s: Option<bool>| s == Some(false);
    if !lines.iter().any(|l| gone(l.0)) {
        return None;
    }
    let mut event = None;
    dock::card(ui, |ui| {
        Frame::NONE.inner_margin(12).show(ui, |ui| {
            for (_, text) in lines.iter().filter(|l| gone(l.0)) {
                let tone = if *text == parts {
                    cc_ui::shell::Tone::Plain
                } else {
                    cc_ui::shell::Tone::Warning
                };
                dock::note(ui, tone, text);
            }
            ui.add_space(Tokens::GAP);
            ui.horizontal(|ui| {
                if forms::push_button(ui, t("Check again"), false) {
                    event = Some(Event::Check);
                }
                if gone(setup.libraries) && forms::push_button(ui, t("Choose a folder…"), false) {
                    event = Some(Event::Folders);
                }
            });
        });
    });
    ui.add_space(12.0);
    event
}
/// A project folder with its name and where it is. `true` when clicked.
pub fn project(ui: &mut Ui, path: &str, exists: bool) -> bool {
    let p = std::path::Path::new(path);
    let name = p.file_name().map_or(path.into(), |n| n.to_string_lossy());
    let place = p.parent().map(short).unwrap_or_default();
    let detail = if exists {
        place
    } else {
        format!("{place} (not found)")
    };
    let row = tree::Entry {
        icon: "folder",
        title: &name,
        detail: &detail,
        tall: true,
        ..Default::default()
    };
    ui.add_enabled_ui(exists, |ui| tree::entry(ui, &row))
        .inner
        .clicked()
}
/// The path as people of this system write it: with "~" for the home folder, on Windows in full.
pub fn short(path: &std::path::Path) -> String {
    if cfg!(windows) {
        return path.display().to_string();
    }
    let home = crate::prefs::home().filter(|h| h.as_os_str().len() > 1);
    match home.and_then(|h| Some(path.strip_prefix(h).ok()?.display().to_string())) {
        Some(rest) if rest.is_empty() => "~".into(),
        Some(rest) => format!("~/{rest}"),
        None => path.display().to_string(),
    }
}
