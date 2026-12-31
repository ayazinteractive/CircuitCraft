use crate::forms::button;
use cc_look::{Tokens, text::t};
use egui::{
    Align, Color32, Frame, Key, KeyboardShortcut, Label, Layout, Margin, Modifiers, RichText,
    ScrollArea, Stroke, TextEdit, Ui, vec2,
};
#[derive(Clone, Debug)]
pub enum Item {
    User(String),
    Agent(String),
    Tool { title: String, status: String },
    Notice(String),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Send(String),
    Stop,
    Connect(usize),
}
pub fn chat(
    ui: &mut Ui,
    agents: &[&str],
    status: &str,
    items: &[Item],
    draft: &mut String,
    busy: bool,
) -> Option<Event> {
    let tk = Tokens::get(ui.ctx());
    let mut event = None;
    Frame::NONE.inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(Tokens::GAP, Tokens::GAP);
        ui.horizontal(|ui| {
            let r = button(ui, &tk, t("Connect"), false);
            egui::Popup::menu(&r).show(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if agents.is_empty() {
                    ui.label(body(t("No agent is installed"), tk.text_dim));
                }
                for (i, agent) in agents.iter().enumerate() {
                    if crate::forms::menu_row(ui, agent, "", false).clicked() {
                        event = Some(Event::Connect(i));
                        ui.close();
                    }
                }
            });
            ui.add(Label::new(body(status, tk.text_dim)).truncate());
        });
        // As the text box grows, the history shrinks by the height measured in the previous frame.
        let key = ui.scope_id().with("composer_height");
        let composer = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(80.0);
        let room = (ui.available_height() - composer - Tokens::GAP).max(40.0);
        ScrollArea::vertical()
            .id_salt("chat_items")
            .max_height(room)
            .min_scrolled_height(40.0)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if items.is_empty() {
                    ui.label(body(t("chat_empty"), tk.text_dim));
                }
                for item in items {
                    show_item(ui, &tk, item);
                }
            });
        let r = ui.scope(|ui| compose(ui, &tk, draft, busy));
        event = r.inner.or(event.take());
        let height = r.response.rect.height();
        if (height - composer).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(key, height));
            ui.ctx().request_repaint();
        }
    });
    event
}
fn body(text: &str, color: Color32) -> RichText {
    RichText::new(text).size(Tokens::BODY).color(color)
}
/// Agents answer in Markdown: headings, bold text, code and lists are shown as such, the rest as it is.
fn rich(ui: &Ui, tk: &Tokens, text: &str) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let mut add = |text: &str, font| {
        job.append(text, 0.0, egui::TextFormat::simple(font, tk.text));
    };
    let strong = || cc_look::fonts::semibold(ui.ctx(), Tokens::BODY);
    let mut fence = false;
    for (n, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fence = !fence;
            continue;
        }
        if n > 0 {
            add("\n", cc_look::fonts::body());
        }
        if fence {
            add(line, cc_look::fonts::mono());
            continue;
        }
        let bare = line.trim_start_matches('#');
        if bare.len() < line.len() && bare.starts_with(' ') {
            add(bare.trim_start(), strong());
            continue;
        }
        let rest = line.trim_start();
        let item = rest.strip_prefix("- ").or(rest.strip_prefix("* "));
        let mut rest = item.map_or_else(|| line.to_owned(), |x| format!("•  {x}"));
        // A sign without its partner is only a sign.
        while let Some((at, sign)) = ["**", "`"]
            .into_iter()
            .filter_map(|s| Some((rest.find(s)?, s)))
            .min()
        {
            let from = at + sign.len();
            let Some(len) = rest[from..].find(sign) else {
                break;
            };
            add(&rest[..at], cc_look::fonts::body());
            let font = if sign == "`" {
                cc_look::fonts::mono()
            } else {
                strong()
            };
            add(&rest[from..from + len], font);
            rest = rest[from + len + sign.len()..].to_owned();
        }
        add(&rest, cc_look::fonts::body());
    }
    job
}
fn show_item(ui: &mut Ui, tk: &Tokens, item: &Item) {
    match item {
        Item::User(text) => {
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                Frame::NONE
                    .fill(tk.accent_soft)
                    .corner_radius(Tokens::RADIUS_LG)
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width() * 0.85);
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.add(Label::new(body(text, tk.text)).wrap());
                        });
                    });
            });
        }
        Item::Agent(text) => {
            ui.add(Label::new(rich(ui, tk, text)).wrap());
        }
        Item::Tool { title, status } => {
            Frame::NONE
                .stroke(Stroke::new(1.0, tk.border))
                .corner_radius(Tokens::RADIUS)
                .inner_margin(Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    // One line: a centered layout would take all the height that is left.
                    let size = vec2(ui.available_width(), Tokens::ICON);
                    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                        let (text, icon) = match status.as_str() {
                            "completed" => ("Done", Some(("check", tk.success))),
                            "failed" => ("Failed", Some(("error", tk.error))),
                            "pending" | "in_progress" => ("Running…", None),
                            other => (other, None),
                        };
                        ui.label(body(text, tk.text_dim));
                        if let Some((icon, ink)) = icon {
                            let size = egui::Vec2::splat(13.0);
                            let (at, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                            cc_look::icons::paint(ui, at, icon, ink);
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(Label::new(body(title, tk.text)).truncate());
                        });
                    });
                });
        }
        Item::Notice(text) => {
            crate::dock::note(ui, crate::shell::Tone::Warning, text);
        }
    }
}
fn compose(ui: &mut Ui, tk: &Tokens, draft: &mut String, busy: bool) -> Option<Event> {
    let mut send = false;
    Frame::NONE
        .fill(tk.control_fill)
        .stroke(Stroke::new(1.0, tk.field_border))
        .corner_radius(Tokens::RADIUS)
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("composer")
                .max_height(120.0)
                .show(ui, |ui| {
                    let r = ui.add(
                        TextEdit::multiline(draft)
                            .id_salt("chat_draft")
                            .hint_text(RichText::new(t("Message")).color(tk.text_dim))
                            .text_color(tk.text)
                            .frame(Frame::NONE)
                            .desired_rows(1)
                            .desired_width(f32::INFINITY)
                            .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter)),
                    );
                    send = r.has_focus()
                        && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
                });
        });
    let stop = ui
        .with_layout(Layout::right_to_left(Align::Min), |ui| {
            let clicked = {
                let ready = !busy && !draft.trim().is_empty();
                button(ui, tk, t(if busy { "Stop" } else { "Send" }), ready).clicked()
            };
            send |= clicked;
            clicked && busy
        })
        .inner;
    if stop {
        return Some(Event::Stop);
    }
    if !send || busy || draft.trim().is_empty() {
        return None;
    }
    Some(Event::Send(std::mem::take(draft).trim().to_owned()))
}
#[cfg(test)]
mod test {
    use super::*;
    use crate::tree::test::{click, frame};
    use egui::{Context, Event as Input, pos2};
    #[test]
    fn markdown_loses_its_signs_and_nothing_else() {
        let ctx = Context::default();
        frame(&ctx, vec![], |ui| {
            let text = "# Plan\n- put **C3** at `VCC`\n2 * 3 ** 4 `\n```\na - b\n```";
            let job = rich(ui, &Tokens::dark(), text);
            assert_eq!(job.text, "Plan\n•  put C3 at VCC\n2 * 3 ** 4 `\na - b");
        });
    }
    #[test]
    fn enter_sends_and_shift_enter_breaks_line() {
        let ctx = Context::default();
        let (mut draft, mut got) = (String::new(), Vec::new());
        let items = [
            Item::User("hi".into()),
            Item::Agent("hello ".repeat(60)),
            Item::Tool {
                title: "erc.run".into(),
                status: "done".into(),
            },
            Item::Notice("offline".into()),
        ];
        let mut bottom = 0.0;
        let mut show = |ui: &mut Ui| {
            got.extend(chat(ui, &["Claude"], "ready", &items, &mut draft, false));
            bottom = ui.min_rect().bottom();
        };
        let enter = |modifiers| Input::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        frame(&ctx, vec![], &mut show);
        frame(&ctx, vec![], &mut show);
        click(&ctx, pos2(100.0, 335.0), &mut show);
        frame(&ctx, vec![Input::Text("a".into())], &mut show);
        let shifted = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(300.0, 400.0),
            )),
            events: vec![
                Input::ModifiersChanged(Modifiers::SHIFT),
                enter(Modifiers::SHIFT),
            ],
            focused: true,
            ..Default::default()
        };
        ctx.run_ui(shifted, &mut show).textures_delta.clear();
        frame(&ctx, vec![Input::Text("b".into())], &mut show);
        frame(
            &ctx,
            vec![
                Input::ModifiersChanged(Modifiers::NONE),
                enter(Modifiers::NONE),
            ],
            &mut show,
        );
        assert!(bottom <= 401.0, "{bottom}");
        assert_eq!(got, [Event::Send("a\nb".into())]);
        assert!(draft.is_empty());
    }
}
