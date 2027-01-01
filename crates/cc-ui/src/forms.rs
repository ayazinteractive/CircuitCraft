use crate::base::{focus_ring, icon_at, line, text_width};
use crate::number;
use cc_look::{Tokens, fonts, text::t};
use egui::{
    Align, Align2, Color32, Frame, Key, Layout, Margin, Response, RichText, Role, ScrollArea,
    Sense, Stroke, StrokeKind, TextEdit, Ui, WidgetInfo, pos2, vec2,
};
/// A 28 pt button; `primary` fills it with the accent color.
pub(crate) fn button(ui: &mut Ui, tk: &Tokens, text: &str, primary: bool) -> Response {
    let font = fonts::medium(ui.ctx(), Tokens::BUTTON);
    let enabled = ui.is_enabled();
    let width = (text_width(ui, text, font.clone()) + 24.0).max(56.0);
    let (rect, r) = ui.allocate_exact_size(vec2(width, Tokens::CONTROL), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    let down = r.is_pointer_button_down_on();
    let (fill, ink, edge) = if primary && enabled {
        let fill = if down {
            tk.accent_fill.lerp_to_gamma(Color32::BLACK, 0.18)
        } else if r.hovered() {
            tk.accent_fill.lerp_to_gamma(Color32::BLACK, 0.08)
        } else {
            tk.accent_fill
        };
        (fill, tk.on_accent, fill)
    } else {
        let fill = match (enabled, down, r.hovered()) {
            (false, ..) => Color32::TRANSPARENT,
            (_, true, _) => tk.pressed,
            (_, _, true) => tk.hover,
            _ if tk.dark => tk.raised,
            _ => tk.control_fill,
        };
        let ink = if enabled { tk.text } else { tk.text_dim };
        let edge = if tk.dark && enabled {
            tk.pressed
        } else {
            tk.border
        };
        (fill, ink, edge)
    };
    let p = ui.painter();
    p.rect(
        rect,
        Tokens::RADIUS,
        fill,
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    p.text(rect.center(), Align2::CENTER_CENTER, text, font, ink);
    if primary && r.has_focus() {
        // The ring has the color of the fill, so it goes around the button.
        let stroke = Stroke::new(1.5, tk.accent);
        p.rect_stroke(
            rect.expand(2.0),
            Tokens::RADIUS + 2,
            stroke,
            StrokeKind::Inside,
        );
    } else {
        focus_ring(ui, rect, &r);
    }
    r
}
/// A standard button for use inside windows; returns `true` when clicked.
pub fn push_button(ui: &mut Ui, text: &str, primary: bool) -> bool {
    let tk = Tokens::get(ui.ctx());
    if primary {
        let now = ui.ctx().cumulative_frame_nr();
        ui.data_mut(|d| d.insert_temp(primary_id(), now));
    }
    button(ui, &tk, text, primary).clicked()
}
fn primary_id() -> egui::Id {
    egui::Id::unique("cc_primary")
}
/// Did a form show its main action in the last frame? Then the toolbar's own steps back: one at a time.
pub(crate) fn has_primary(ui: &Ui) -> bool {
    let last = ui.data(|d| d.get_temp::<u64>(primary_id()));
    last.is_some_and(|n| n + 1 >= ui.ctx().cumulative_frame_nr())
}
/// A 28 pt icon button with a tooltip; returns `true` when clicked.
pub fn icon_push(ui: &mut Ui, icon: &str, text: &str) -> bool {
    let enabled = ui.is_enabled();
    crate::base::icon_button(ui, icon, text, "", enabled, false).clicked()
}
/// A section title with a line of space above it.
pub fn heading(ui: &mut Ui, text: &str) {
    let tk = Tokens::get(ui.ctx());
    ui.add_space(Tokens::GAP);
    let font = fonts::semibold(ui.ctx(), Tokens::HEADING);
    ui.label(RichText::new(text).font(font).color(tk.text));
}
/// A label on the left and a 28 pt control filling the rest of the width.
fn row<R>(ui: &mut Ui, label: &str, control: impl FnOnce(&mut Ui, &Tokens) -> R) -> R {
    row_of(ui, Tokens::CONTROL, label, control)
}
fn row_of<R>(
    ui: &mut Ui,
    height: f32,
    label: &str,
    control: impl FnOnce(&mut Ui, &Tokens) -> R,
) -> R {
    let tk = Tokens::get(ui.ctx());
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), height),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_height(height);
            ui.spacing_mut().item_spacing.x = Tokens::GAP;
            let width = (ui.available_width() * 0.36).clamp(Tokens::LABEL, 150.0);
            let (rect, r) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            let font = fonts::body();
            let full = text_width(ui, label, font.clone());
            line(
                ui,
                rect.left_center(),
                Align2::LEFT_CENTER,
                label,
                font,
                tk.text_dim,
                width,
            );
            if full > width {
                r.on_hover_text(label);
            }
            control(ui, &tk)
        },
    )
    .inner
}
/// How a text field looks right now.
struct Look<'a> {
    hint: &'a str,
    /// Shown at the right inside the field.
    unit: &'a str,
    bad: bool,
    mono: bool,
    secret: bool,
}
/// A 28 pt text field with the given id, as wide as the space left.
fn field(ui: &mut Ui, id: egui::Id, look: &Look, draft: &mut String, left: i8) -> Response {
    let tk = Tokens::get(ui.ctx());
    let focus = ui.memory(|m| m.has_focus(id));
    let (width, edge) = match (look.bad, focus) {
        (true, _) => (1.5, tk.error),
        (_, true) => (1.5, tk.accent),
        _ => (1.0, tk.field_border),
    };
    let font = if look.mono {
        fonts::mono()
    } else {
        fonts::body()
    };
    let unit = if look.unit.is_empty() {
        0.0
    } else {
        text_width(ui, look.unit, fonts::body()) + 6.0
    };
    let margin = Margin {
        left,
        right: 8 + unit as i8,
        top: 0,
        bottom: 0,
    };
    let fill = if ui.is_enabled() {
        tk.control_fill
    } else {
        tk.panel
    };
    let r = ui.add_sized(
        vec2(ui.available_width(), Tokens::CONTROL),
        TextEdit::singleline(draft)
            .id(id)
            .password(look.secret)
            .font(font)
            .text_color(if ui.is_enabled() {
                tk.text
            } else {
                tk.text_dim
            })
            .hint_text(RichText::new(look.hint).color(tk.text_dim))
            .align(Align2::LEFT_CENTER)
            .min_size(vec2(0.0, Tokens::CONTROL))
            .frame(
                Frame::NONE
                    .fill(fill)
                    .corner_radius(Tokens::RADIUS)
                    .inner_margin(margin),
            ),
    );
    let rect = r.rect;
    ui.painter().rect_stroke(
        rect,
        Tokens::RADIUS,
        Stroke::new(width, edge),
        StrokeKind::Inside,
    );
    if unit > 0.0 {
        let at = pos2(rect.right() - 8.0, rect.center().y);
        ui.painter().text(
            at,
            Align2::RIGHT_CENTER,
            look.unit,
            fonts::body(),
            tk.text_dim,
        );
    }
    r
}
/// A field whose draft lives in memory, so the caller may rebuild the value from the model every frame.
/// Returns the text on Enter, or when focus is lost; Escape discards it. `bool`: it was Enter.
fn draft_field(
    ui: &mut Ui,
    label: &str,
    now: &str,
    look: &mut Look,
    good: impl Fn(&str) -> bool,
) -> Option<(String, bool)> {
    let id = ui.make_persistent_id(("text_row", label));
    let mut draft = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| now.to_owned());
    look.bad = draft != now && !good(&draft);
    let r = field(ui, id, look, &mut draft, 8);
    r.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::TextInput, true, label);
        info.current_text_value = Some(draft.clone());
        info
    });
    if r.gained_focus() && !now.is_empty() {
        // A value is replaced more often than edited; a second click puts the cursor into it.
        select_all(ui, id, &draft);
    }
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, draft));
        return None;
    }
    ui.data_mut(|d| d.remove_temp::<String>(id));
    let (escape, enter) = ui.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter)));
    (r.lost_focus() && !escape).then_some((draft, enter))
}
pub(crate) fn select_all(ui: &Ui, id: egui::Id, text: &str) {
    let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
    let all = egui::text::CCursorRange::two(
        egui::text::CCursor::new(0),
        egui::text::CCursor::new(text.chars().count()),
    );
    state.cursor.set_char_range(Some(all));
    state.store(ui.ctx(), id);
}
/// `true` only on Enter, or when focus is lost with changed text; Escape discards the typed text.
pub fn text_row(ui: &mut Ui, label: &str, value: &mut String) -> bool {
    typed_row(ui, label, value, false)
}
/// `text_row` for numbers written with a range or a suffix, such as "5.8-6.2" or "10u".
pub fn figure_row(ui: &mut Ui, label: &str, value: &mut String) -> bool {
    typed_row(ui, label, value, true)
}
fn typed_row(ui: &mut Ui, label: &str, value: &mut String, mono: bool) -> bool {
    row(ui, label, |ui, _| {
        let mut look = Look {
            hint: "",
            unit: "",
            bad: false,
            mono,
            secret: false,
        };
        let Some((text, enter)) = draft_field(ui, label, value, &mut look, |_| true) else {
            return false;
        };
        let changed = *value != text;
        *value = text;
        changed || enter
    })
}
/// `text_row` for several objects: `None` shows "Mixed" and stays that way until something is typed.
pub fn mixed_row(ui: &mut Ui, label: &str, value: &mut Option<String>) -> bool {
    row(ui, label, |ui, _| {
        let now = value.clone().unwrap_or_default();
        let mut look = Look {
            hint: if value.is_none() { t("Mixed") } else { "" },
            unit: "",
            bad: false,
            mono: false,
            secret: false,
        };
        match draft_field(ui, label, &now, &mut look, |_| true) {
            Some((text, _)) if text != now => {
                *value = Some(text);
                true
            }
            _ => false,
        }
    })
}
/// A number with its unit. Accepts "10k", "4k7", "0.2mm" and "2*1.27"; `None` shows "Mixed".
/// `true` when a different number was entered; text that is not a number is marked and never applied.
pub fn number_row(ui: &mut Ui, label: &str, value: &mut Option<f64>, unit: &str) -> bool {
    row(ui, label, |ui, _| {
        let now = value.map(|v| number::show(v, unit)).unwrap_or_default();
        let mut look = Look {
            hint: if value.is_none() { t("Mixed") } else { "" },
            unit,
            bad: false,
            mono: true,
            secret: false,
        };
        let good = |s: &str| number::parse(s, unit).is_some();
        let typed = draft_field(ui, label, &now, &mut look, good);
        match typed.filter(|(text, _)| *text != now) {
            Some((text, _)) => match number::parse(&text, unit) {
                Some(v) if *value != Some(v) => {
                    *value = Some(v);
                    true
                }
                _ => false,
            },
            None => false,
        }
    })
}
/// A field without a label is called by its hint.
fn named(r: &Response, hint: &str, text: &str) {
    r.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::TextInput, true, hint);
        info.current_text_value = Some(text.to_owned());
        info
    });
}
/// A field without a label that changes on every keystroke. With `take` it gets the keyboard and its text is
/// selected, so typing replaces it.
pub fn live_field(ui: &mut Ui, hint: &str, text: &mut String, take: bool) -> Response {
    let id = ui.make_persistent_id(("live_field", hint));
    let look = Look {
        hint,
        unit: "",
        bad: false,
        mono: false,
        secret: false,
    };
    let r = field(ui, id, &look, text, 8);
    named(&r, hint, text);
    if take {
        r.request_focus();
        select_all(ui, id, text);
    }
    r
}
/// A field for a password or a key, which it never shows. `true` on Enter.
pub fn secret_row(ui: &mut Ui, label: &str, hint: &str, text: &mut String) -> bool {
    row(ui, label, |ui, _| {
        let id = ui.make_persistent_id(("secret_row", label));
        let look = Look {
            hint,
            unit: "",
            bad: false,
            mono: false,
            secret: true,
        };
        let r = field(ui, id, &look, text, 8);
        named(&r, label, if text.is_empty() { "" } else { "•••" });
        r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
    })
}
/// A field with a lens and a button that clears it. It changes on every keystroke.
pub fn search_field(ui: &mut Ui, hint: &str, text: &mut String) -> Response {
    let tk = Tokens::get(ui.ctx());
    let id = ui.make_persistent_id(("search_field", hint));
    let look = Look {
        hint,
        unit: "",
        bad: false,
        mono: false,
        secret: false,
    };
    let mut r = field(ui, id, &look, text, 28);
    named(&r, hint, text);
    let y = r.rect.center().y;
    icon_at(ui, pos2(r.rect.left() + 15.0, y), "search", tk.text_dim);
    if !text.is_empty() {
        let at = egui::Rect::from_center_size(pos2(r.rect.right() - 14.0, y), vec2(22.0, 22.0));
        let clear = ui.interact(at, id.with("clear"), Sense::click());
        clear.widget_info(|| WidgetInfo::labeled(Role::Button, true, t("Clear")));
        let ink = if clear.hovered() {
            tk.text
        } else {
            tk.text_dim
        };
        cc_look::icons::paint(ui, at.shrink(5.0), "close", ink);
        focus_ring(ui, at, &clear);
        if clear.on_hover_text(t("Clear")).clicked() {
            text.clear();
            r.mark_changed();
        }
    }
    r
}
/// A dropdown. An index outside `options` shows "Mixed".
pub fn choice_row(ui: &mut Ui, label: &str, options: &[&str], index: &mut usize) -> bool {
    row(ui, label, |ui, tk| {
        let before = *index;
        let size = vec2(ui.available_width(), Tokens::CONTROL);
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        let text = options.get(before).copied().unwrap_or(t("Mixed"));
        let enabled = ui.is_enabled();
        r.widget_info(|| WidgetInfo::labeled(Role::ComboBox, enabled, format!("{label}: {text}")));
        let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&r));
        let fill = if r.hovered() || open {
            tk.hover
        } else {
            tk.control_fill
        };
        let edge = Stroke::new(1.0, tk.field_border);
        ui.painter()
            .rect(rect, Tokens::RADIUS, fill, edge, StrokeKind::Inside);
        focus_ring(ui, rect, &r);
        let ink = if enabled && before < options.len() {
            tk.text
        } else {
            tk.text_dim
        };
        let at = pos2(rect.left() + 8.0, rect.center().y);
        let room = rect.width() - 32.0;
        line(ui, at, Align2::LEFT_CENTER, text, fonts::body(), ink, room);
        let arrow = egui::Rect::from_center_size(
            pos2(rect.right() - 13.0, rect.center().y),
            vec2(12.0, 12.0),
        );
        cc_look::icons::paint(ui, arrow, "chevron_down", tk.text_dim);
        egui::Popup::menu(&r).width(rect.width()).show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for (i, option) in options.iter().enumerate() {
                    if menu_row(ui, option, "", i == before).clicked() {
                        *index = i;
                        ui.close();
                    }
                }
            });
        });
        *index != before
    })
}
/// A standard button that opens a menu.
pub fn menu_button(ui: &mut Ui, text: &str, body: impl FnOnce(&mut Ui)) {
    let tk = Tokens::get(ui.ctx());
    // Room for the arrow.
    let r = button(ui, &tk, &format!("{text}\u{2003}"), false);
    let enabled = ui.is_enabled();
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    let at =
        egui::Rect::from_center_size(r.rect.right_center() - vec2(13.0, 0.0), vec2(12.0, 12.0));
    cc_look::icons::paint(ui, at, "chevron_down", tk.text_dim);
    egui::Popup::menu(&r).show(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        body(ui);
    });
}
/// A row in the menu of `menu_button`; it closes the menu.
pub fn menu_item(ui: &mut Ui, text: &str) -> bool {
    let hit = menu_row(ui, text, "", false).clicked();
    if hit {
        ui.close();
    }
    hit
}
/// A row of a menu with an optional shortcut; the chosen one has a check mark.
pub(crate) fn menu_row(ui: &mut Ui, text: &str, key: &str, chosen: bool) -> Response {
    let tk = Tokens::get(ui.ctx());
    let key = crate::base::keycap(key);
    let keys = if key.is_empty() {
        0.0
    } else {
        text_width(ui, &key, fonts::body()) + 24.0
    };
    let need = text_width(ui, text, fonts::body()) + 40.0 + keys;
    let size = vec2(ui.available_width().max(need), Tokens::MENU_ROW);
    let r = crate::base::hit(ui, size, text, ui.is_enabled(), false);
    let ink = if ui.is_enabled() {
        tk.text
    } else {
        tk.text_dim
    };
    let y = r.rect.center().y;
    if chosen {
        icon_at(ui, pos2(r.rect.left() + 14.0, y), "check", tk.accent);
    }
    let p = ui.painter();
    let at = pos2(r.rect.left() + 28.0, y);
    p.text(at, Align2::LEFT_CENTER, text, fonts::body(), ink);
    let at = pos2(r.rect.right() - 8.0, y);
    p.text(at, Align2::RIGHT_CENTER, key, fonts::body(), tk.text_dim);
    r
}
/// Two to four choices side by side.
pub fn segmented_row(ui: &mut Ui, label: &str, options: &[&str], index: &mut usize) -> bool {
    row(ui, label, |ui, tk| {
        let before = *index;
        let size = vec2(ui.available_width(), Tokens::CONTROL);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let edge = Stroke::new(1.0, tk.field_border);
        ui.painter().rect(
            rect,
            Tokens::RADIUS,
            tk.control_fill,
            edge,
            StrokeKind::Inside,
        );
        let width = (rect.width() - 4.0) / options.len().max(1) as f32;
        for (i, option) in options.iter().enumerate() {
            let min = rect.min + vec2(2.0 + width * i as f32, 2.0);
            let cell = egui::Rect::from_min_size(min, vec2(width, rect.height() - 4.0));
            let r = ui.interact(cell, ui.scope_id().with((label, i)), Sense::click());
            let on = i == before;
            r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, *option));
            if on {
                ui.painter()
                    .rect_filled(cell, Tokens::RADIUS - 2, tk.accent_soft);
            }
            let ink = if on || r.hovered() {
                tk.text
            } else {
                tk.text_dim
            };
            let font = fonts::medium(ui.ctx(), Tokens::BODY);
            line(
                ui,
                cell.center(),
                Align2::CENTER_CENTER,
                option,
                font,
                ink,
                width - 8.0,
            );
            focus_ring(ui, cell, &r);
            if r.clicked() {
                *index = i;
            }
        }
        *index != before
    })
}
pub fn check_row(ui: &mut Ui, label: &str, value: &mut bool) -> bool {
    let tk = Tokens::get(ui.ctx());
    let size = vec2(ui.available_width(), Tokens::ROW);
    let (rect, mut r) = ui.allocate_exact_size(size, Sense::click());
    if r.clicked() {
        *value = !*value;
        r.mark_changed();
    }
    let enabled = ui.is_enabled();
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, *value, label));
    let mark =
        egui::Rect::from_center_size(pos2(rect.left() + 8.0, rect.center().y), vec2(16.0, 16.0));
    let (fill, edge) = match (enabled, *value) {
        (false, _) => (tk.panel_header, tk.border),
        (_, true) => (tk.accent_fill, tk.accent_fill),
        _ => (tk.control_fill, tk.control_border),
    };
    ui.painter()
        .rect(mark, 4.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    if *value {
        let ink = if enabled { tk.on_accent } else { tk.text_dim };
        cc_look::icons::paint(ui, mark.shrink(2.0), "check", ink);
    }
    let ink = if enabled { tk.text } else { tk.text_dim };
    let at = pos2(rect.left() + 24.0, rect.center().y);
    line(
        ui,
        at,
        Align2::LEFT_CENTER,
        label,
        fonts::body(),
        ink,
        rect.width() - 24.0,
    );
    focus_ring(ui, rect, &r);
    r.changed()
}
/// A value that cannot be changed here, in a lower row than the fields.
pub fn info_row(ui: &mut Ui, label: &str, value: &str) {
    row_of(ui, 20.0, label, |ui, tk| {
        let text = RichText::new(value).size(Tokens::BODY).color(tk.text);
        // Can be marked and copied.
        ui.add(egui::Label::new(text).truncate().selectable(true));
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
            let want: &[&str] = if committed { &["x"] } else { &[] };
            assert_eq!(commits, want);
        }
    }
    #[test]
    fn numbers_apply_only_when_they_are_numbers() {
        for (typed, want) in [("2*1.27", Some(2.54)), ("wide", None), ("0.2", None)] {
            let (ctx, mut got) = (Context::default(), None);
            let mut show = |ui: &mut Ui| {
                let mut v = Some(0.2);
                if number_row(ui, "Width", &mut v, "mm") {
                    got = v;
                }
            };
            click(&ctx, pos2(200.0, 15.0), &mut show);
            // The first click selects the old number, so typing replaces it.
            frame(&ctx, vec![Event::Text(typed.into())], &mut show);
            frame(&ctx, key(Key::Enter), &mut show);
            frame(&ctx, vec![], &mut show);
            assert_eq!(got, want, "{typed}");
        }
    }
    #[test]
    fn mixed_values_stay_unless_something_is_typed() {
        for (typed, want) in [("", None), ("1k", Some("1k"))] {
            let (ctx, mut got) = (Context::default(), None);
            let mut show = |ui: &mut Ui| {
                let mut v = None;
                if mixed_row(ui, "Value", &mut v) {
                    got = v;
                }
                choice_row(ui, "Side", &["Top", "Bottom"], &mut usize::MAX.clone());
            };
            click(&ctx, pos2(200.0, 15.0), &mut show);
            frame(&ctx, vec![Event::Text(typed.into())], &mut show);
            frame(&ctx, key(Key::Enter), &mut show);
            assert_eq!(got.as_deref(), want);
        }
    }
    #[test]
    fn choices_and_checks_react_to_a_click() {
        let ctx = Context::default();
        let (mut side, mut on) = (0, false);
        click(&ctx, pos2(270.0, 15.0), |ui| {
            segmented_row(ui, "Side", &["Top", "Bottom"], &mut side);
            check_row(ui, "Locked", &mut on);
        });
        click(&ctx, pos2(60.0, 50.0), |ui| {
            segmented_row(ui, "Side", &["Top", "Bottom"], &mut side);
            check_row(ui, "Locked", &mut on);
        });
        assert_eq!((side, on), (1, true));
    }
}
