use crate::base::{hit, icon_at, icon_button, line, tip};
use crate::forms::{button, menu_row};
use cc_look::{Tokens, fonts, text::t};
use egui::{
    Align, Align2, Color32, Frame, Id, Key, KeyboardShortcut, Label, Layout, Margin, Modifiers,
    RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2, pos2, vec2,
};
#[derive(Clone, Debug)]
pub enum Item<'a> {
    User(&'a str),
    Agent(&'a str),
    /// What the agent thought before it answered; folded.
    Thought(&'a str),
    /// The details unfold on a click.
    Tool {
        title: std::borrow::Cow<'a, str>,
        status: &'a str,
        detail: &'a str,
    },
    /// Steps with their status.
    Plan(&'a [(String, String)]),
    Notice(&'a str),
    /// A button for what was just said.
    Action(&'a str, Event),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// Send the draft.
    Send,
    Stop,
    Connect(usize),
    /// Change the address or the key of a service.
    SetUp(usize),
    /// Look for installed agents again.
    Look,
    Disconnect,
    /// Start a new conversation.
    New,
    /// Show or hide the agent's own settings.
    Settings,
    Undo,
    Retry,
    /// Take an attachment away.
    Detach(usize),
    /// A choice of `View::attach`.
    Attach(usize),
}
pub struct Agent<'a> {
    pub name: &'a str,
    /// The command that installs it, if it is not there.
    pub install: Option<&'a str>,
    /// A service that takes a key, not a program.
    pub service: bool,
    /// It was set up before, which can be changed.
    pub set_up: bool,
}
pub struct View<'a> {
    pub agents: &'a [Agent<'a>],
    /// The agent in use; without one the panel offers the agents.
    pub agent: Option<&'a str>,
    pub status: &'a str,
    /// The agent has settings, and whether they are shown.
    pub settings: Option<bool>,
    /// The number of the first item. An item keeps its number when older ones are taken away.
    pub first: usize,
    pub count: usize,
    /// Asked only for the items that are drawn, counted from 0.
    pub item: &'a dyn Fn(usize) -> Item<'a>,
    /// Slash commands and what they do.
    pub commands: &'a [(String, String)],
    /// What goes along with the next message.
    pub attached: &'a [&'a str],
    /// What the agent is told about the screen with the next message.
    pub screen: &'a str,
    /// What can be attached.
    pub attach: &'a [&'a str],
    pub busy: bool,
    /// The agent was asked to stop and has not done so yet.
    pub stopping: bool,
}
pub fn chat(ui: &mut Ui, v: &View, draft: &mut String) -> Option<Event> {
    let tk = Tokens::get(ui.ctx());
    let mut event = None;
    Frame::NONE.inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(Tokens::GAP, Tokens::GAP);
        if let Some(agent) = v.agent {
            event = header(ui, &tk, v, agent);
        }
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
                rows(ui, v.first, v.count, |ui, i| {
                    let hit = show_item(ui, &tk, &(v.item)(i), v.busy);
                    event = hit.or(event);
                });
                if v.agent.is_none() {
                    crate::dock::rows(ui, |ui| event = agents(ui, &tk, v).or(event.take()));
                } else if v.count == 0 {
                    let hint = t("Ask it to draw, check, simulate or route this project.");
                    crate::dock::empty(ui, hint, None);
                }
            });
        let r = ui.scope(|ui| compose(ui, &tk, v, draft));
        event = r.inner.or(event);
        let height = r.response.rect.height();
        if (height - composer).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(key, height));
            ui.ctx().request_repaint();
        }
    });
    event
}
/// Draws the rows in view and leaves room for the others by the height they had. Rows that were never drawn at this
/// width are measured a few per frame.
fn rows(ui: &mut Ui, first: usize, count: usize, mut draw: impl FnMut(&mut Ui, usize)) {
    // The number of the first row, then the width and the height of each.
    type Known = (usize, Vec<(f32, f32)>);
    let key = ui.scope_id().with("heights");
    let (from, mut known) = ui.data_mut(|d| d.remove_temp::<Known>(key).unwrap_or_default());
    let gone = first.checked_sub(from).unwrap_or(known.len());
    known.drain(..gone.min(known.len()));
    known.resize(count, (0.0, Tokens::ROW));
    let width = ui.available_width();
    // A little more than what is seen, so that the keyboard reaches the next row.
    let seen = ui.clip_rect().expand(100.0);
    let mut measures = 50;
    for (i, (at_width, height)) in known.iter_mut().enumerate() {
        let top = ui.cursor().top();
        if top > seen.bottom() || top + *height < seen.top() {
            if *at_width == width || measures == 0 {
                ui.allocate_exact_size(vec2(width, *height), Sense::hover());
                continue;
            }
            measures -= 1;
        }
        let r = ui.push_id(first + i, |ui| draw(ui, i)).response;
        (*at_width, *height) = (width, r.rect.height());
    }
    if measures == 0 {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(key, (first, known)));
}
/// The next frame puts the cursor into the message.
pub fn focus(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(focus_id(), true));
}
fn focus_id() -> Id {
    Id::unique("cc_focus_chat")
}
fn header(ui: &mut Ui, tk: &Tokens, v: &View, agent: &str) -> Option<Event> {
    let mut event = None;
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (icon, text, active, what) in [
                ("close", "Disconnect", false, Event::Disconnect),
                ("new", "New conversation", false, Event::New),
                (
                    "settings",
                    "Settings of the agent",
                    v.settings == Some(true),
                    Event::Settings,
                ),
            ] {
                if what == Event::Settings && v.settings.is_none() {
                    continue;
                }
                if icon_button(ui, icon, t(text), "", true, active).clicked() {
                    event = Some(what);
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(body(agent, tk.text).font(fonts::semibold(ui.ctx(), Tokens::BODY)));
                ui.add(Label::new(body(v.status, tk.text_dim)).truncate());
            });
        });
    });
    event
}
/// The agents to choose from: a button for those that are there, the way to get the others.
fn agents(ui: &mut Ui, tk: &Tokens, v: &View) -> Option<Event> {
    let mut event = None;
    let any = v.agents.iter().any(|a| a.install.is_none() && !a.service);
    ui.add(Label::new(body(v.status, tk.text_dim)).wrap());
    let (mut main, mut first_service) = (any, true);
    let here = |service| move |x: &(usize, &Agent)| x.1.service == service && x.1.install.is_none();
    let all = || v.agents.iter().enumerate();
    for (i, a) in all().filter(here(false)).chain(all().filter(here(true))) {
        if a.service && std::mem::take(&mut first_service) {
            ui.add_space(Tokens::GAP);
            ui.add(Label::new(body(t("Or use a service with an API key:"), tk.text_dim)).wrap());
        }
        let size = vec2(ui.available_width(), Tokens::CONTROL);
        ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            let r = button(ui, tk, t("Connect"), std::mem::take(&mut main));
            r.widget_info(|| {
                let name = format!("{} {}", t("Connect"), a.name);
                egui::WidgetInfo::labeled(egui::Role::Button, true, name)
            });
            if r.clicked() {
                event = Some(Event::Connect(i));
            }
            if a.set_up {
                let text = format!("{} {}", t("Change"), a.name);
                if icon_button(ui, "settings", &text, "", true, false).clicked() {
                    event = Some(Event::SetUp(i));
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(Label::new(body(a.name, tk.text)).truncate());
            });
        });
    }
    if v.agents.iter().all(|a| a.install.is_none()) {
        return event;
    }
    let more = if any {
        t("To use another one, install it in a terminal:")
    } else {
        t("Install one of these in a terminal, then look again:")
    };
    ui.add_space(Tokens::GAP);
    ui.add(Label::new(body(more, tk.text_dim)).wrap());
    for a in v.agents {
        if let Some(command) = a.install {
            command_row(ui, a.name, command);
        }
    }
    if button(ui, tk, t("Look again"), false).clicked() {
        event = Some(Event::Look);
    }
    event
}
/// A command for the terminal below its name, with a button that copies it.
pub fn command_row(ui: &mut Ui, name: &str, command: &str) {
    let tk = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let room = rect.width() - Tokens::CONTROL - Tokens::GAP;
    let left = rect.left();
    let at = pos2(left, rect.top() + 11.0);
    let align = Align2::LEFT_CENTER;
    line(ui, at, align, name, fonts::body(), tk.text, room);
    let at = pos2(left, rect.top() + 28.0);
    line(ui, at, align, command, fonts::mono(), tk.text_dim, room);
    let side = Vec2::splat(Tokens::CONTROL);
    let copy = egui::Rect::from_min_size(pos2(rect.right() - side.x, rect.top() + 6.0), side);
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(copy).id_salt(command));
    if icon_button(&mut ui, "copy", t("Copy the command"), "", true, false).clicked() {
        ui.ctx().copy_text(command.to_owned());
    }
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
/// A line that unfolds what is below it. Returns whether it is open.
fn fold(ui: &mut Ui, tk: &Tokens, name: &str, can: bool, add: impl FnOnce(&mut Ui, f32)) -> bool {
    let id = ui.scope_id().with("fold");
    let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(false);
    let size = vec2(ui.available_width(), Tokens::CONTROL);
    let back = ui.painter().add(egui::Shape::Noop);
    let r = if can {
        hit(ui, size, name, true, false)
    } else {
        ui.allocate_exact_size(size, Sense::hover()).1
    };
    let plate = egui::Shape::rect_filled(r.rect, Tokens::RADIUS, tk.group);
    ui.painter().set(back, plate);
    if can {
        if r.clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(id, open));
        }
        let icon = if open {
            "chevron_down"
        } else {
            "chevron_right"
        };
        let at = pos2(r.rect.right() - 10.0, r.rect.center().y);
        let small = egui::Rect::from_center_size(at, Vec2::splat(10.0));
        cc_look::icons::paint(ui, small, icon, tk.text_dim);
    }
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(r.rect));
    add(&mut inner, r.rect.width() - 22.0);
    open && can
}
fn show_item(ui: &mut Ui, tk: &Tokens, item: &Item, busy: bool) -> Option<Event> {
    match item {
        Item::User(text) => {
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                Frame::NONE
                    .fill(tk.accent_soft)
                    .corner_radius(Tokens::RADIUS_LG)
                    .inner_margin(Margin::symmetric(12, 8))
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
        Item::Thought(text) => {
            let name = t("Thoughts");
            let open = fold(ui, tk, name, true, |ui, room| {
                let at = ui.max_rect().left_center() + vec2(10.0, 0.0);
                let align = Align2::LEFT_CENTER;
                line(ui, at, align, name, fonts::body(), tk.text_dim, room);
            });
            if open {
                ui.add(Label::new(body(text, tk.text_dim)).wrap());
            }
        }
        Item::Tool {
            title,
            status,
            detail,
        } => {
            let (text, icon, ink) = match *status {
                "completed" => ("Done", "check", tk.success),
                "failed" => ("Failed", "error", tk.error),
                "cancelled" => ("Stopped", "stop", tk.text_dim),
                "pending" | "in_progress" if busy => ("Running…", "run", tk.accent),
                "pending" | "in_progress" => ("Not finished", "stop", tk.text_dim),
                other => (other, "info", tk.text_dim),
            };
            let name = format!("{title}: {text}");
            let open = fold(ui, tk, &name, !detail.is_empty(), |ui, room| {
                let rect = ui.max_rect();
                let y = rect.center().y;
                icon_at(ui, pos2(rect.left() + 16.0, y), icon, ink);
                let at = pos2(rect.left() + room, y);
                let align = Align2::RIGHT_CENTER;
                let dim = tk.text_dim;
                let used = line(ui, at, align, text, fonts::body(), dim, room / 2.0);
                let at = pos2(rect.left() + 32.0, y);
                let room = room - used - 40.0;
                let align = Align2::LEFT_CENTER;
                line(ui, at, align, title, fonts::body(), tk.text, room);
            });
            if open {
                Frame::NONE
                    .fill(tk.control_fill)
                    .corner_radius(Tokens::RADIUS)
                    .inner_margin(Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            let text = RichText::new(*detail).font(fonts::mono());
                            ui.add(Label::new(text.color(tk.text_dim)).wrap());
                        });
                    });
            }
        }
        Item::Plan(steps) => {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let done = steps.iter().filter(|s| s.1 == "completed").count();
                let title = format!("{} {done}/{}", t("Plan"), steps.len());
                let font = fonts::semibold(ui.ctx(), Tokens::BODY);
                ui.label(RichText::new(title).font(font).color(tk.text));
                for (text, status) in *steps {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (icon, ink, words) = match status.as_str() {
                            "completed" => ("check", tk.success, tk.text_dim),
                            "in_progress" => ("run", tk.accent, tk.text),
                            _ => ("minus", tk.text_dim, tk.text),
                        };
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::splat(Tokens::ICON), Sense::hover());
                        let small = egui::Rect::from_center_size(rect.center(), Vec2::splat(12.0));
                        cc_look::icons::paint(ui, small, icon, ink);
                        ui.add(Label::new(body(text, words)).wrap());
                    });
                }
            });
        }
        Item::Notice(text) => {
            crate::dock::note(ui, crate::shell::Tone::Warning, text);
        }
        Item::Action(text, event) => {
            if button(ui, tk, text, false).clicked() {
                return Some(*event);
            }
        }
    }
    None
}
/// The slash commands that fit what was typed so far.
fn suggestions(ui: &mut Ui, v: &View, draft: &mut String) {
    let Some(typed) = draft.strip_prefix('/') else {
        return;
    };
    if typed.contains(char::is_whitespace) {
        return;
    }
    let typed = typed.to_lowercase();
    let fits = |c: &&(String, String)| c.0.to_lowercase().starts_with(&typed) && c.0 != typed;
    let mut chosen = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (name, about) in v.commands.iter().filter(fits).take(5) {
            let r = menu_row(ui, &format!("/{name}"), "", false);
            if tip(r, about, "").clicked() {
                chosen = Some(format!("/{name} "));
            }
        }
    });
    if let Some(text) = chosen {
        *draft = text;
        focus(ui.ctx());
    }
}
fn compose(ui: &mut Ui, tk: &Tokens, v: &View, draft: &mut String) -> Option<Event> {
    let mut send = false;
    let mut event = None;
    suggestions(ui, v, draft);
    if v.agent.is_some() && !v.screen.is_empty() {
        let text = format!("{} {}", t("Sees:"), v.screen);
        let about = t("The assistant is told what is open and selected when you send a message.");
        ui.add(Label::new(body(&text, tk.text_dim)).truncate())
            .on_hover_text(about);
    }
    if !v.attached.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(4.0);
            for (i, name) in v.attached.iter().enumerate() {
                let width = crate::base::text_width(ui, name, fonts::body());
                let room = ui.max_rect().width();
                let size = vec2((width + 40.0).min(room), Tokens::CONTROL);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let edge = Stroke::new(1.0, tk.border);
                let inside = egui::StrokeKind::Inside;
                ui.painter().rect_stroke(rect, Tokens::RADIUS, edge, inside);
                let at = pos2(rect.left() + 8.0, rect.center().y);
                let align = Align2::LEFT_CENTER;
                let room = rect.width() - 38.0;
                line(ui, at, align, name, fonts::body(), tk.text, room);
                let close = rect.with_min_x(rect.right() - Tokens::CONTROL);
                let place = egui::UiBuilder::new().max_rect(close).id_salt(i);
                let text = format!("{} {name}", t("Remove"));
                let mut ui = ui.new_child(place);
                if icon_button(&mut ui, "close", &text, "", true, false).clicked() {
                    event = Some(Event::Detach(i));
                }
            }
        });
    }
    Frame::NONE
        .fill(tk.control_fill)
        .stroke(Stroke::new(1.0, tk.field_border))
        .corner_radius(Tokens::RADIUS + 2)
        .inner_margin(Margin::symmetric(12, 9))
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
                    if ui.data_mut(|d| d.remove_temp::<bool>(focus_id())).is_some() {
                        r.request_focus();
                    }
                    send = r.has_focus()
                        && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
                });
        });
    ui.horizontal(|ui| {
        let r = icon_button(ui, "plus", t("Attach"), "", true, false);
        egui::Popup::menu(&r).show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, name) in v.attach.iter().enumerate() {
                if menu_row(ui, name, "", false).clicked() {
                    event = Some(Event::Attach(i));
                    ui.close();
                }
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let (text, hint) = match (v.busy, v.stopping) {
                (false, _) => ("Send", ""),
                (_, false) => ("Stop", ""),
                _ => ("End now", "Disconnect the agent without waiting for it"),
            };
            let ready = !v.busy && v.agent.is_some() && !draft.trim().is_empty();
            let clicked = tip(button(ui, tk, t(text), ready), t(hint), "").clicked();
            if clicked && v.busy {
                event = Some(Event::Stop);
            }
            send |= clicked;
        });
    });
    if send && !v.busy && !draft.trim().is_empty() {
        return Some(Event::Send);
    }
    event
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
    fn view<'a>(count: usize, item: &'a dyn Fn(usize) -> Item<'a>) -> View<'a> {
        View {
            agents: &[],
            screen: "",
            agent: Some("Claude"),
            status: "Ready",
            settings: None,
            first: 0,
            count,
            item,
            commands: &[],
            attached: &[],
            attach: &[],
            busy: false,
            stopping: false,
        }
    }
    #[test]
    fn a_flood_of_rows_draws_only_what_is_seen() {
        let ctx = Context::default();
        let drawn = std::cell::Cell::new(0);
        let item = |i: usize| {
            drawn.set(drawn.get() + 1);
            Item::Tool {
                title: format!("call {i}").into(),
                status: "completed",
                detail: "x",
            }
        };
        let (mut draft, mut view) = (String::new(), view(20_000, &item));
        for _ in 0..3 {
            drawn.set(0);
            frame(&ctx, vec![], |ui| {
                chat(ui, &view, &mut draft);
            });
            assert!((1..120).contains(&drawn.get()), "{}", drawn.get());
        }
        // Once all are measured only those in view are left, also when old ones went.
        view.count = 300;
        for first in [0, 0, 0, 0, 0, 0, 0, 0, 100] {
            view.first = first;
            drawn.set(0);
            frame(&ctx, vec![], |ui| {
                chat(ui, &view, &mut draft);
            });
        }
        assert!((1..80).contains(&drawn.get()), "{}", drawn.get());
    }
    #[test]
    fn enter_sends_and_shift_enter_breaks_line() {
        let ctx = Context::default();
        let (mut draft, mut got) = (String::new(), Vec::new());
        let long = "hello ".repeat(60);
        let items = [
            Item::User("hi"),
            Item::Agent(&long),
            Item::Tool {
                title: "erc.run".into(),
                status: "done",
                detail: "",
            },
            Item::Notice("offline"),
        ];
        let item = |i: usize| items[i].clone();
        let view = view(items.len(), &item);
        let mut bottom = 0.0;
        let mut show = |ui: &mut Ui| {
            if chat(ui, &view, &mut draft) == Some(Event::Send) {
                got.push(std::mem::take(&mut draft));
            }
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
        assert_eq!(got, ["a\nb"]);
        assert!(draft.is_empty());
    }
}
