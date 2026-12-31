//! The start page.
use cc_look::{Tokens, fonts, text::t};
use cc_ui::{forms, tree};
use egui::{Align, Frame, Layout, RichText, Ui};

pub enum Event {
    Command(&'static str),
    Open(String),
    /// Back to the project that is open.
    Back,
}
/// `recent`: folders and whether they still exist. `current` is the project that is open.
pub fn show(ui: &mut Ui, recent: &[(String, bool)], current: &str) -> Option<Event> {
    let tk = Tokens::get(ui.ctx());
    let mut event = None;
    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(tk.panel))
        .show(ui, |ui| {
            let full = ui.max_rect();
            let width = 560.0_f32.min(full.width() - 48.0);
            let mut column = full;
            column.min.x = full.center().x - width / 2.0;
            column.max.x = full.center().x + width / 2.0;
            column.min.y += (full.height() * 0.14).min(120.0);
            ui.scope_builder(egui::UiBuilder::new().max_rect(column), |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(Tokens::GAP, 0.0);
                let font = fonts::semibold(ui.ctx(), Tokens::TITLE);
                ui.label(RichText::new("CircuitCraft").font(font).color(tk.text));
                ui.add_space(4.0);
                let about = t("Schematic, simulation and board in one project.");
                ui.label(RichText::new(about).color(tk.text_dim));
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    for (i, (id, label)) in [
                        ("project.new", "New project"),
                        ("project.open", "Open…"),
                        ("project.sample", "Open sample"),
                    ]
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
                ui.add_space(28.0);
                let font = fonts::semibold(ui.ctx(), Tokens::HEADING);
                let head = RichText::new(t("Recent projects"))
                    .font(font)
                    .color(tk.text);
                ui.label(head);
                ui.add_space(6.0);
                if recent.is_empty() {
                    let text = t("Projects you save or open appear here.");
                    ui.label(RichText::new(text).color(tk.text_dim));
                }
                // The icons of the rows line up with the text above.
                let mut rows = ui
                    .available_rect_before_wrap()
                    .expand2(egui::vec2(12.0, 0.0));
                rows.max.y = full.bottom();
                let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rows));
                egui::ScrollArea::vertical().show(&mut ui, |ui| {
                    for (path, exists) in recent {
                        if project(ui, path, *exists) {
                            event = Some(Event::Open(path.clone()));
                        }
                    }
                });
            });
        });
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
/// The path with "~" for the home folder.
pub fn short(path: &std::path::Path) -> String {
    let home = std::env::home_dir().filter(|h| h.as_os_str().len() > 1);
    match home.and_then(|h| Some(path.strip_prefix(h).ok()?.display().to_string())) {
        Some(rest) if rest.is_empty() => "~".into(),
        Some(rest) => format!("~/{rest}"),
        None => path.display().to_string(),
    }
}
