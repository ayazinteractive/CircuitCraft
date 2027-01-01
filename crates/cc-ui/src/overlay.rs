//! What lies above the workspace: windows, the command palette, questions, notices and progress.
use crate::base::{icon_at, icon_button, line};
use crate::forms;
use crate::shell::Tone;
use crate::tree::{self, Entry};
use cc_look::{Tokens, fonts};
use egui::{
    Align, Align2, Color32, Context, Frame, Id, Key, Layout, Margin, Modal, Modifiers, Rect,
    RichText, ScrollArea, Sense, Stroke, Ui, Vec2, pos2, vec2,
};

fn raised(ctx: &Context) -> Frame {
    let tk = Tokens::get(ctx);
    let style = ctx.global_style();
    Frame::NONE
        .fill(tk.raised)
        .stroke(Stroke::new(1.0, tk.border))
        .corner_radius(Tokens::RADIUS_LG)
        .shadow(style.visuals.popup_shadow)
}
fn modal(ctx: &Context, id: Id) -> Modal {
    modal_in(ctx, id, Modal::default_area(id))
}
fn modal_in(ctx: &Context, id: Id, area: egui::Area) -> Modal {
    let shade = if Tokens::get(ctx).dark { 100 } else { 56 };
    // Otherwise egui starts with 600 x 400 and cuts what is larger.
    Modal::new(id)
        .area(area.default_size(ctx.content_rect().size()))
        // Cards inside stand out from it.
        .frame(raised(ctx).fill(Tokens::get(ctx).panel))
        .backdrop_color(Color32::from_black_alpha(shade))
}
/// The title and the close button of a window; `true` when it was clicked.
fn head(ui: &mut Ui, title: &str) -> bool {
    let tk = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
    let font = fonts::semibold(ui.ctx(), Tokens::HEADING);
    let at = rect.left_center() + vec2(16.0, 0.0);
    let room = rect.width() - 70.0;
    line(ui, at, Align2::LEFT_CENTER, title, font, tk.text, room);
    let at = pos2(rect.right() - 24.0, rect.center().y);
    let at = Rect::from_center_size(at, Vec2::splat(Tokens::CONTROL));
    let mut close = false;
    let mut corner = ui.new_child(egui::UiBuilder::new().max_rect(at));
    close |= icon_button(&mut corner, "close", "Close", "Escape", true, false).clicked();
    close
}
/// A titled window in the middle of the screen; the rest of the UI waits.
/// `false` when the user closed it with Esc, the close button or a click outside.
pub fn window(
    ctx: &Context,
    _icon: &str,
    title: &str,
    width: f32,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let screen = ctx.content_rect().size();
    let mut close = false;
    let shown = modal(ctx, Id::unique(("cc_window", title))).show(ctx, |ui| {
        ui.set_width(width.min(screen.x - 40.0));
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        close = head(ui, title);
        ScrollArea::vertical()
            .id_salt("cc_window_body")
            .max_height(screen.y - 100.0)
            // Content that grows later must not be held at the height the window had before.
            .min_scrolled_height(screen.y - 100.0)
            .show(ui, |ui| {
                let margin = Margin {
                    left: 16,
                    right: 16,
                    top: 0,
                    bottom: 16,
                };
                Frame::NONE.inner_margin(margin).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(Tokens::GAP);
                    body(ui);
                });
            });
    });
    !(close || shown.should_close())
}
/// A page of a window with a list of pages at the left.
#[derive(Clone, Copy, Debug)]
pub struct Page {
    pub icon: &'static str,
    pub title: &'static str,
}
/// A two-pane window: pages at the left, the chosen one at the right. It keeps its size on every page.
pub fn pages(
    ctx: &Context,
    title: &str,
    list: &[Page],
    page: &mut usize,
    body: impl FnOnce(&mut Ui, usize),
) -> bool {
    let tk = Tokens::get(ctx);
    let screen = ctx.content_rect().size();
    let size = vec2(
        780.0_f32.min(screen.x - 40.0),
        520.0_f32.min(screen.y - 40.0),
    );
    let side = 196.0;
    let mut close = false;
    let shown = modal(ctx, Id::unique(("cc_window", title))).show(ctx, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let (left, right) = rect.split_left_right_at_x(rect.left() + side);
        let r = Tokens::RADIUS_LG;
        let corners = egui::CornerRadius {
            nw: r,
            sw: r,
            ne: 0,
            se: 0,
        };
        ui.painter()
            .rect_filled(left.shrink(1.0), corners, tk.app_bar);
        ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
            let (at, _) = ui.allocate_exact_size(vec2(side, 50.0), Sense::hover());
            let font = fonts::semibold(ui.ctx(), Tokens::HEADING);
            let at = at.left_center() + vec2(16.0, 0.0);
            line(
                ui,
                at,
                Align2::LEFT_CENTER,
                title,
                font,
                tk.text,
                side - 24.0,
            );
            Frame::NONE.inner_margin(Margin::ZERO).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (i, p) in list.iter().enumerate() {
                    let row = Entry {
                        icon: p.icon,
                        title: p.title,
                        selected: i == *page,
                        ..Default::default()
                    };
                    if tree::entry(ui, &row).clicked() {
                        *page = i;
                    }
                }
            });
        });
        *page = (*page).min(list.len().saturating_sub(1));
        let name = list.get(*page).map_or("", |p| p.title);
        ui.scope_builder(egui::UiBuilder::new().max_rect(right), |ui| {
            close = head(ui, name);
            ScrollArea::vertical()
                .id_salt(("cc_page", *page))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let margin = Margin {
                        left: 16,
                        right: 16,
                        top: 4,
                        bottom: 16,
                    };
                    Frame::NONE.inner_margin(margin).show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::splat(Tokens::GAP);
                        body(ui, *page);
                    });
                });
        });
    });
    !(close || shown.should_close())
}
/// A question with up to three answers, the safest first in `answers` and the main one last.
/// Returns the index of the answer; Esc and a click outside are the first one.
pub fn confirm(ctx: &Context, title: &str, text: &str, answers: &[&str]) -> Option<usize> {
    let tk = Tokens::get(ctx);
    let mut got = None;
    let mut focused = false;
    let shown = modal(ctx, Id::unique("cc_confirm")).show(ctx, |ui| {
        ui.set_width(420.0);
        Frame::NONE.inner_margin(Margin::same(24)).show(ui, |ui| {
            let font = fonts::semibold(ui.ctx(), Tokens::HEADING);
            ui.label(RichText::new(title).font(font).color(tk.text));
            ui.add(egui::Label::new(RichText::new(text).color(tk.text_dim)).wrap());
            ui.add_space(Tokens::GAP);
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                for (i, answer) in answers.iter().enumerate().rev() {
                    let main = i + 1 == answers.len();
                    let r = forms::button(ui, &tk, answer, main);
                    focused |= r.has_focus();
                    if r.clicked() {
                        got = Some(i);
                    }
                }
            });
        });
    });
    // A button with the focus takes Enter for itself.
    if !focused && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
        got = got.or(answers.len().checked_sub(1));
    }
    got.or(shown.should_close().then_some(0))
}

/// What a line of the command palette stands for; also its order when several match equally well.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Command,
    Sheet,
    Part,
    Net,
}
/// One line of the command palette.
#[derive(Clone, Debug)]
pub struct Command {
    pub kind: Kind,
    pub id: String,
    pub icon: String,
    pub title: String,
    pub detail: String,
    pub key: String,
}
/// Lower is better; `None` does not match. Every word must be in the title, the id or the detail.
fn rank(query: &str, c: &Command) -> Option<(u8, Kind)> {
    let title = c.title.to_lowercase();
    let all = format!(
        "{title} {} {}",
        c.id.to_lowercase(),
        c.detail.to_lowercase()
    );
    if !query.split_whitespace().all(|w| all.contains(w)) {
        return None;
    }
    let place = if title == query {
        0
    } else if title.starts_with(query) {
        1
    } else if title
        .split([' ', '/', '-', '_'])
        .any(|w| w.starts_with(query))
    {
        2
    } else if title.contains(query) {
        3
    } else {
        4
    };
    Some((place, c.kind))
}
const SHOWN: usize = 60;
/// Searches commands, sheets, parts and nets while `open`. Returns the index of the chosen item.
pub fn command_palette(
    ctx: &Context,
    open: &mut bool,
    query: &mut String,
    items: &[Command],
) -> Option<usize> {
    let state = Id::unique("cc_command_palette");
    if !*open {
        ctx.data_mut(|d| d.remove::<usize>(state));
        return None;
    }
    // Keys are consumed before the text box sees them; otherwise it drops focus on Esc and Enter.
    let [up, down, enter, escape] = ctx.input_mut(|i| {
        [Key::ArrowUp, Key::ArrowDown, Key::Enter, Key::Escape]
            .map(|k| i.consume_key(Modifiers::NONE, k))
    });
    if escape {
        *open = false;
        return None;
    }
    let tk = Tokens::get(ctx);
    let mut selected = ctx.data(|d| d.get_temp::<usize>(state)).unwrap_or(0);
    let mut chosen = None;
    let area = Modal::default_area(state).anchor(Align2::CENTER_TOP, vec2(0.0, 64.0));
    let shown = modal_in(ctx, state, area).show(ctx, |ui| {
        ui.set_width(560.0_f32.min(ctx.content_rect().width() - 40.0));
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.horizontal(|ui| {
            let (at, _) = ui.allocate_exact_size(vec2(44.0, 48.0), Sense::hover());
            icon_at(ui, at.center() + vec2(2.0, 0.0), "search", tk.text_dim);
            let hint = cc_look::text::t("search_hint");
            let edit = ui.add_sized(
                vec2(ui.available_width() - 16.0, 48.0),
                egui::TextEdit::singleline(query)
                    .font(egui::FontId::proportional(Tokens::HEADING))
                    .text_color(tk.text)
                    .hint_text(RichText::new(hint).color(tk.text_dim))
                    .align(Align2::LEFT_CENTER)
                    .frame(Frame::NONE),
            );
            edit.request_focus();
            if edit.changed() {
                selected = 0;
            }
        });
        let words = query.trim().to_lowercase();
        let ranked = items.iter().enumerate();
        let mut found: Vec<_> = ranked
            .filter_map(|(i, c)| Some((rank(&words, c)?, i)))
            .collect();
        found.sort_unstable();
        if down {
            selected += 1;
        }
        if up {
            selected = selected.saturating_sub(1);
        }
        let more = found.len().saturating_sub(SHOWN);
        found.truncate(SHOWN);
        selected = selected.min(found.len().saturating_sub(1));
        if enter {
            chosen = found.get(selected).map(|f| f.1);
        }
        let x = ui.max_rect().x_range();
        ui.painter()
            .hline(x, ui.cursor().top(), Stroke::new(1.0, tk.border));
        if found.is_empty() {
            let text = cc_look::text::t("No matches");
            Frame::NONE.inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.label(RichText::new(text).color(tk.text_dim));
            });
            return;
        }
        let small = egui::FontId::proportional(Tokens::SMALL);
        let height = 364.0_f32.min(ctx.content_rect().height() - 160.0);
        ScrollArea::vertical().max_height(height).show(ui, |ui| {
            ui.add_space(4.0);
            for (n, (_, i)) in found.into_iter().enumerate() {
                let Some(c) = items.get(i) else { continue };
                let key = crate::base::keycap(&c.key);
                let row = Entry {
                    icon: &c.icon,
                    title: &c.title,
                    detail: &c.detail,
                    end: &key,
                    selected: n == selected,
                    tall: false,
                };
                let r = tree::entry(ui, &row);
                if n == selected && (up || down) {
                    r.scroll_to_me(None);
                }
                if r.clicked() {
                    chosen = Some(i);
                }
            }
            if more > 0 {
                let text = format!("{more} more. Keep typing to narrow the list.");
                let (at, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
                let at = at.left_center() + vec2(16.0, 0.0);
                line(
                    ui,
                    at,
                    Align2::LEFT_CENTER,
                    &text,
                    small,
                    tk.text_dim,
                    400.0,
                );
            }
            ui.add_space(4.0);
        });
    });
    if shown.should_close() || chosen.is_some() {
        *open = false;
    }
    if chosen.is_some() {
        query.clear();
    }
    ctx.data_mut(|d| d.insert_temp(state, selected));
    chosen
}

/// The name of the thing that is being dragged, beside the pointer.
pub fn drag_label(ctx: &Context, at: egui::Pos2, text: &str) {
    egui::Area::new(Id::unique("cc_drag"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(at + vec2(12.0, 8.0))
        .show(ctx, |ui| {
            let frame = raised(ctx).inner_margin(Margin::symmetric(10, 6));
            frame.show(ui, |ui| ui.label(text));
        });
}
/// Marks the place where a dragged thing may be dropped.
pub fn drop_mark(ui: &Ui, area: Rect) {
    let tk = Tokens::get(ui.ctx());
    let edge = Stroke::new(2.0, tk.accent);
    ui.painter().rect_stroke(
        area.shrink(1.0),
        Tokens::RADIUS,
        edge,
        egui::StrokeKind::Inside,
    );
}
/// The place of notices: the bottom center, above the status bar and the zoom buttons.
fn bottom(ctx: &Context, id: &str, body: impl FnOnce(&mut Ui)) -> egui::Response {
    egui::Area::new(Id::unique(id))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, [0.0, -92.0])
        .show(ctx, |ui| {
            raised(ctx)
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, body);
        })
        .response
}
/// A card of a guided tour in the place of the notices. `Some(true)` goes on, `Some(false)` ends the tour.
pub fn step(ctx: &Context, title: &str, text: &str, at: usize, of: usize) -> Option<bool> {
    let tk = Tokens::get(ctx);
    let mut hit = None;
    bottom(ctx, "cc_step", |ui| {
        ui.set_width(380.0);
        ui.add_space(6.0);
        let font = fonts::semibold(ui.ctx(), Tokens::HEADING);
        ui.label(RichText::new(title).font(font).color(tk.text));
        ui.add(egui::Label::new(RichText::new(text).color(tk.text)).wrap());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} of {of}", at + 1)).color(tk.text_dim));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let last = at + 1 >= of;
                if forms::push_button(ui, if last { "Done" } else { "Next" }, true) {
                    hit = Some(!last);
                }
                if !last && forms::push_button(ui, "Skip the tour", false) {
                    hit = Some(false);
                }
            });
        });
        ui.add_space(4.0);
    });
    hit
}
/// What the user did with a notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Action,
    Close,
    /// The pointer rests on it, so it is being read.
    Read,
}
/// A short notice with an optional action.
pub fn toast(ctx: &Context, tone: Tone, text: &str, action: Option<&str>) -> Option<Hit> {
    let tk = Tokens::get(ctx);
    let mut hit = None;
    let r = bottom(ctx, "cc_notice", |ui| {
        let (icon, ink) = crate::shell::tone(ui, tone);
        let room = 520.0_f32.min(ctx.content_rect().width() - 140.0);
        let galley = ui
            .painter()
            .layout(text.to_owned(), fonts::body(), tk.text, room);
        ui.horizontal(|ui| {
            let (at, _) = ui.allocate_exact_size(vec2(16.0, Tokens::CONTROL), Sense::hover());
            icon_at(ui, at.center(), icon, ink);
            let size = vec2(galley.size().x, galley.size().y.max(Tokens::CONTROL));
            let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Alert, true, text));
            let at = Align2::LEFT_CENTER.anchor_size(rect.left_center(), galley.size());
            ui.painter().galley(at.min, galley, tk.text);
            if action.is_some_and(|a| forms::push_button(ui, a, false)) {
                hit = Some(Hit::Action);
            }
            if icon_button(ui, "close", "Close", "", true, false).clicked() {
                hit = Some(Hit::Close);
            }
        });
    });
    hit.or(r.contains_pointer().then_some(Hit::Read))
}
/// A running job in the place of the notices. `true` when Cancel was clicked.
pub fn busy(ctx: &Context, text: &str, stopping: bool) -> bool {
    let tk = Tokens::get(ctx);
    let mut hit = false;
    bottom(ctx, "cc_busy", |ui| {
        ui.horizontal(|ui| {
            ui.set_min_height(Tokens::CONTROL);
            ui.add(egui::Spinner::new().size(14.0).color(tk.accent));
            ui.label(RichText::new(text).color(tk.text));
            ui.add_space(Tokens::GAP);
            ui.add_enabled_ui(!stopping, |ui| {
                hit = forms::push_button(ui, "Cancel", false);
            });
        });
    });
    hit
}
/// A thin bar for work of unknown length, with a line of text above it.
pub fn progress(ui: &mut Ui, text: &str) {
    let tk = Tokens::get(ui.ctx());
    ui.label(RichText::new(text).color(tk.text_dim));
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, text));
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, 2.0, tk.pressed);
    let still = ui.style().animation_time == 0.0;
    let t = if still {
        0.5
    } else {
        ui.ctx().request_repaint();
        (ui.input(|i| i.time) / 1.4).fract() as f32
    };
    let part = rect.width() * 0.3;
    let x = rect.left() - part + (rect.width() + part) * t;
    let at = Rect::from_min_size(pos2(x, rect.top()), vec2(part, 4.0));
    p.rect_filled(at, 2.0, tk.accent);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn frame(ctx: &Context, events: Vec<egui::Event>, mut add: impl FnMut(&mut Ui)) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 700.0))),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| add(ui)).textures_delta.clear();
    }
    pub fn click(at: egui::Pos2) -> Vec<egui::Event> {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        vec![egui::Event::PointerMoved(at), button(true), button(false)]
    }
    fn key(key: Key) -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]
    }
    fn item(kind: Kind, title: &str) -> Command {
        Command {
            kind,
            id: title.to_lowercase(),
            icon: "net".into(),
            title: title.into(),
            detail: String::new(),
            key: String::new(),
        }
    }
    #[test]
    fn palette_ranks_filters_and_uses_keys() {
        let ctx = Context::default();
        let items = [
            item(Kind::Net, "ROUTE_EN"),
            item(Kind::Command, "Autoroute"),
            item(Kind::Command, "Route track"),
            item(Kind::Command, "Run ERC"),
        ];
        let (mut open, mut query, mut got) = (true, "ROUTE".to_owned(), None);
        // The command that starts with the word, then the net, then the one with the word inside.
        for events in [vec![], key(Key::ArrowDown), key(Key::Enter)] {
            frame(&ctx, events, |ui| {
                got = command_palette(ui.ctx(), &mut open, &mut query, &items).or(got);
            });
        }
        assert_eq!(got, Some(0));
        assert!(!open && query.is_empty());
        open = true;
        frame(&ctx, key(Key::Escape), |ui| {
            let hit = command_palette(ui.ctx(), &mut open, &mut query, &items);
            assert_eq!(hit, None);
        });
        assert!(!open);
    }
    #[test]
    fn click_outside_closes_palette_window_and_question() {
        for (at, stays) in [(pos2(500.0, 90.0), true), (pos2(10.0, 600.0), false)] {
            let ctx = Context::default();
            let (mut open, mut query) = (true, String::new());
            for events in [vec![], vec![], click(at)] {
                frame(&ctx, events, |ui| {
                    command_palette(ui.ctx(), &mut open, &mut query, &[]);
                });
            }
            assert_eq!(open, stays);
        }
        for (at, stays) in [(pos2(500.0, 350.0), true), (pos2(10.0, 600.0), false)] {
            let ctx = Context::default();
            let (mut open, mut two, mut answer) = (true, true, None);
            for events in [vec![], vec![], click(at)] {
                frame(&ctx, events, |ui| {
                    open = window(ui.ctx(), "settings", "Test", 400.0, |ui| {
                        ui.allocate_space(vec2(100.0, 200.0));
                    });
                });
            }
            for events in [vec![], vec![], click(at)] {
                frame(&ctx, events, |ui| {
                    let list = [Page {
                        icon: "info",
                        title: "One",
                    }];
                    two = pages(ui.ctx(), "Two", &list, &mut 0, |_, _| ());
                });
            }
            for events in [vec![], vec![], click(at)] {
                frame(&ctx, events, |ui| {
                    answer = confirm(ui.ctx(), "Save?", "Text", &["Cancel", "Save"]);
                });
            }
            assert_eq!((open, two, answer), (stays, stays, (!stays).then_some(0)));
        }
    }
    #[test]
    fn a_window_uses_the_height_of_the_screen() {
        let ctx = Context::default();
        let mut shown = 0.0;
        // The content grows while the window is open.
        for height in [100.0, 100.0, 540.0, 540.0, 540.0] {
            frame(&ctx, vec![], |ui| {
                window(ui.ctx(), "settings", "Test", 400.0, |ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(100.0, height), Sense::hover());
                    shown = rect.intersect(ui.clip_rect()).height();
                });
            });
        }
        assert_eq!(shown, 540.0);
    }
    #[test]
    fn enter_gives_the_main_answer() {
        let (ctx, mut got) = (Context::default(), None);
        for events in [vec![], key(Key::Enter)] {
            frame(&ctx, events, |ui| {
                got = confirm(ui.ctx(), "Save?", "Text", &["Cancel", "Discard", "Save"]);
            });
        }
        assert_eq!(got, Some(2));
        // Unless Tab went to another one: right to left, so the second is "Discard".
        let ctx = Context::default();
        got = None;
        for events in [
            vec![],
            key(Key::Tab),
            vec![],
            key(Key::Tab),
            vec![],
            key(Key::Enter),
            vec![],
        ] {
            frame(&ctx, events, |ui| {
                let answers = ["Cancel", "Discard", "Save"];
                got = got.or(confirm(ui.ctx(), "Save?", "Text", &answers));
            });
        }
        assert_eq!(got, Some(1));
    }
}
