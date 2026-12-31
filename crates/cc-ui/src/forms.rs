use crate::tree::{card, header};
use cc_look::{Tokens, text::t};
use egui::{
    Align, Button, ComboBox, Frame, Key, Layout, Margin, RichText, ScrollArea, Stroke, TextEdit,
    Ui, vec2,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Cancel,
    Apply,
    Done,
}
/// A card with a header, a scrolling body and a Cancel / Apply / Done footer.
pub fn tool_panel(
    ui: &mut Ui,
    icon: &str,
    title: &str,
    body: impl FnOnce(&mut Ui),
) -> Option<Action> {
    let tk = Tokens::get(ui.ctx());
    let mut action = None;
    card(&tk).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        header(ui, &tk, Some(icon), title);
        let room = (ui.available_height() - Tokens::FOOTER).max(Tokens::CONTROL);
        ScrollArea::vertical()
            .id_salt("tool_body")
            .max_height(room)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                Frame::NONE.inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(Tokens::GAP, Tokens::GAP);
                    body(ui);
                });
            });
        let width = ui.available_width();
        let line = ui.cursor().top();
        ui.painter()
            .hline(ui.max_rect().x_range(), line, Stroke::new(1.0, tk.border));
        ui.allocate_ui_with_layout(
            vec2(width, Tokens::FOOTER),
            Layout::right_to_left(Align::Center),
            |ui| {
                ui.set_min_height(Tokens::FOOTER);
                ui.spacing_mut().item_spacing.x = Tokens::GAP;
                ui.add_space(12.0);
                for (a, text) in [
                    (Action::Done, "done"),
                    (Action::Apply, "apply"),
                    (Action::Cancel, "cancel"),
                ] {
                    if button(ui, &tk, t(text), a == Action::Done).clicked() {
                        action = Some(a);
                    }
                }
            },
        );
    });
    action
}
/// A 28 pt button; `primary` fills it with the accent color.
pub(crate) fn button(ui: &mut Ui, tk: &Tokens, text: &str, primary: bool) -> egui::Response {
    let (fill, ink, edge) = if primary {
        (tk.accent, tk.on_accent, tk.accent)
    } else {
        (tk.control_fill, tk.text, tk.border)
    };
    ui.add(
        Button::new(RichText::new(text).size(Tokens::BUTTON).color(ink))
            .fill(fill)
            .stroke(Stroke::new(1.0, edge))
            .corner_radius(Tokens::RADIUS)
            .min_size(vec2(56.0, Tokens::CONTROL)),
    )
}
/// A standard button for use inside windows; returns `true` when clicked.
pub fn push_button(ui: &mut Ui, text: &str, primary: bool) -> bool {
    let tk = Tokens::get(ui.ctx());
    button(ui, &tk, text, primary).clicked()
}
/// A section title with a line of space above it.
pub fn heading(ui: &mut Ui, text: &str) {
    let tk = Tokens::get(ui.ctx());
    ui.add_space(Tokens::GAP);
    ui.label(RichText::new(text).size(Tokens::HEADING).color(tk.text));
}
/// A label on the left and a 28 pt control filling the rest of the width.
fn row<R>(ui: &mut Ui, label: &str, control: impl FnOnce(&mut Ui, &Tokens) -> R) -> R {
    let tk = Tokens::get(ui.ctx());
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), Tokens::CONTROL),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_height(Tokens::CONTROL);
            let width = Tokens::LABEL.max(ui.available_width() * 0.35);
            ui.allocate_ui_with_layout(
                vec2(width, Tokens::CONTROL),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_width(width);
                    let text = RichText::new(label).size(Tokens::BODY).color(tk.text_dim);
                    ui.add(egui::Label::new(text).truncate());
                },
            );
            control(ui, &tk)
        },
    )
    .inner
}
/// `true` only on Enter, or when focus is lost with changed text; Escape discards the typed text.
pub fn text_row(ui: &mut Ui, label: &str, value: &mut String) -> bool {
    row(ui, label, |ui, tk| {
        let id = ui.make_persistent_id(("text_row", label));
        // The draft lives in memory, so the caller may rebuild the value from the model every frame.
        let mut draft = ui
            .data(|d| d.get_temp::<String>(id))
            .unwrap_or_else(|| value.clone());
        let r = ui.add_sized(
            vec2(ui.available_width(), Tokens::CONTROL),
            TextEdit::singleline(&mut draft)
                .id(id)
                .text_color(tk.text)
                .frame(
                    Frame::NONE
                        .fill(tk.control_fill)
                        .stroke(Stroke::new(
                            1.0,
                            if ui.memory(|m| m.has_focus(id)) {
                                tk.accent
                            } else {
                                tk.border
                            },
                        ))
                        .corner_radius(Tokens::RADIUS)
                        .inner_margin(Margin::symmetric(8, 4)),
                ),
        );
        if r.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, draft));
            return false;
        }
        ui.data_mut(|d| d.remove_temp::<String>(id));
        if !r.lost_focus() || ui.input(|i| i.key_pressed(Key::Escape)) {
            return false;
        }
        let changed = *value != draft;
        *value = draft;
        changed || ui.input(|i| i.key_pressed(Key::Enter))
    })
}
pub fn choice_row(ui: &mut Ui, label: &str, options: &[&str], index: &mut usize) -> bool {
    row(ui, label, |ui, tk| {
        let before = *index;
        ui.spacing_mut().interact_size.y = Tokens::CONTROL;
        ComboBox::from_id_salt(("choice_row", label))
            .width(ui.available_width())
            .truncate()
            .selected_text(
                RichText::new(options.get(before).copied().unwrap_or_default())
                    .size(Tokens::BODY)
                    .color(tk.text),
            )
            .show_ui(ui, |ui| {
                for (i, option) in options.iter().enumerate() {
                    ui.selectable_value(index, i, *option);
                }
            });
        *index != before
    })
}
pub fn check_row(ui: &mut Ui, label: &str, value: &mut bool) -> bool {
    row(ui, label, |ui, _| {
        let r = ui.checkbox(value, "");
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *value, label));
        r.changed()
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Listen,
    Reset,
}
/// A shortcut: click the key to record a new one; Reset is enabled only if the key was `changed`.
pub fn key_row(
    ui: &mut Ui,
    label: &str,
    key: &str,
    listening: bool,
    changed: bool,
) -> Option<KeyAction> {
    row(ui, label, |ui, tk| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let reset = ui
                .add_enabled_ui(changed, |ui| button(ui, tk, t("Reset"), false))
                .inner;
            let text = if listening { t("Press a key") } else { key };
            let record = button(ui, tk, text, listening);
            record.widget_info(|| {
                let name = format!("{label}: {text}");
                egui::WidgetInfo::labeled(egui::Role::Button, true, name)
            });
            if record.clicked() {
                Some(KeyAction::Listen)
            } else {
                reset.clicked().then_some(KeyAction::Reset)
            }
        })
        .inner
    })
}
pub fn info_row(ui: &mut Ui, label: &str, value: &str) {
    row(ui, label, |ui, tk| {
        let text = RichText::new(value).size(Tokens::BODY).color(tk.text);
        ui.add(egui::Label::new(text).truncate());
    });
}
#[cfg(test)]
mod test {
    use super::*;
    use crate::tree::test::{click, frame};
    use egui::{Context, Event, Modifiers, pos2};
    fn key(key: Key) -> Vec<Event> {
        vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]
    }
    #[test]
    fn text_commits_on_enter_not_while_typing() {
        for (end, committed) in [(Key::Enter, true), (Key::Escape, false)] {
            let ctx = Context::default();
            let mut commits = Vec::new();
            // The value comes from the model every frame.
            let mut show = |ui: &mut Ui| {
                let mut v = "10k".to_owned();
                if text_row(ui, "Value", &mut v) {
                    commits.push(v);
                }
            };
            click(&ctx, pos2(280.0, 15.0), &mut show);
            frame(&ctx, vec![Event::Text("x".into())], &mut show);
            frame(&ctx, vec![], &mut show);
            frame(&ctx, key(end), &mut show);
            frame(&ctx, vec![], &mut show);
            let want: &[&str] = if committed { &["10kx"] } else { &[] };
            assert_eq!(commits, want);
        }
    }
    #[test]
    fn panel_footer_fits_and_done_works() {
        let ctx = Context::default();
        let (mut got, mut bottom) = (None, 0.0);
        click(&ctx, pos2(260.0, 370.0), |ui| {
            got = tool_panel(ui, "place", "Place", |ui| {
                for i in 0..40 {
                    info_row(ui, &format!("Row {i}"), "1");
                }
            })
            .or(got);
            bottom = ui.min_rect().bottom();
        });
        assert!(bottom <= 401.0, "{bottom}");
        assert_eq!(got, Some(Action::Done));
    }
}
