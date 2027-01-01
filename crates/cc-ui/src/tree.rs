use crate::base::{focus_ring, line};
use cc_look::{Tokens, fonts, icons, text::t};
use egui::{Align2, Rect, Response, ScrollArea, Sense, Shape, Stroke, Ui, pos2, vec2};
const ROW: f32 = Tokens::ROW;
const INDENT: f32 = 14.0;
const ICON: f32 = Tokens::ICON;
#[derive(Clone, Debug)]
pub struct Row {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub depth: usize,
    pub open: Option<bool>,
    pub visible: Option<bool>,
    pub selected: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Select(String),
    Toggle(String),
    Eye(String),
}
/// Scrolling rows.
pub fn list(ui: &mut Ui, rows: &[Row]) -> Option<Event> {
    list_with(ui, rows, Sense::click(), |_, _| ())
}
/// `list` with more for every row, such as a menu or something to drag, which `sense` has to allow.
pub fn list_with(
    ui: &mut Ui,
    rows: &[Row],
    sense: Sense,
    mut more: impl FnMut(&Response, &Row),
) -> Option<Event> {
    let tk = Tokens::get(ui.ctx());
    let mut event = None;
    ScrollArea::vertical()
        .id_salt("browser_rows")
        .auto_shrink([false, true])
        .show_rows(ui, ROW, rows.len(), |ui, range| {
            for row in rows.get(range).unwrap_or_default() {
                event = show_row(ui, &tk, row, sense, &mut more).or(event.take());
            }
        });
    event
}
fn show_row(
    ui: &mut Ui,
    tk: &Tokens,
    row: &Row,
    sense: Sense,
    more: &mut impl FnMut(&Response, &Row),
) -> Option<Event> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let id = ui.scope_id().with(("row", &row.id));
    let hit = ui.interact(rect, id, sense);
    more(&hit, row);
    hit.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::ListItem, true, row.selected, &row.label)
    });
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    mark(ui, rect, &hit, row.selected);
    let mut event = hit.clicked().then(|| Event::Select(row.id.clone()));
    let cell = |x: f32| Rect::from_center_size(pos2(x, rect.center().y), vec2(ICON, ICON));
    let mut x = rect.left() + 18.0 + row.depth as f32 * INDENT;
    if let Some(open) = row.open {
        let c = cell(x).center();
        let pts = if open {
            [vec2(-3.5, -1.75), vec2(0.0, 1.75), vec2(3.5, -1.75)]
        } else {
            [vec2(-1.75, -3.5), vec2(1.75, 0.0), vec2(-1.75, 3.5)]
        };
        p.add(Shape::line(
            pts.map(|v| c + v).to_vec(),
            Stroke::new(1.5, tk.text_dim),
        ));
        let r = ui.interact(cell(x).expand(4.0), id.with("open"), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &row.label));
        if r.clicked() {
            event = Some(Event::Toggle(row.id.clone()));
        }
    }
    x += 18.0;
    let hidden = row.visible == Some(false);
    icons::paint(
        ui,
        cell(x),
        &row.icon,
        if row.selected { tk.accent } else { tk.text_dim },
    );
    let mut right = rect.right() - 14.0;
    if let Some(visible) = row.visible {
        let eye = cell(rect.right() - 22.0);
        right = eye.left() - 6.0;
        let r = ui
            .interact(eye.expand(4.0), id.with("eye"), Sense::click())
            .on_hover_text(t(if visible { "Hide" } else { "Show" }));
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, true, visible, &row.label)
        });
        let color = if r.hovered() { tk.text } else { tk.text_dim };
        icons::paint(ui, eye, if visible { "eye" } else { "eye_off" }, color);
        if r.clicked() {
            event = Some(Event::Eye(row.id.clone()));
        }
    }
    let left = x + 14.0;
    let ink = if hidden { tk.disabled } else { tk.text };
    let at = pos2(left, rect.center().y);
    let room = right - left;
    let used = line(
        ui,
        at,
        Align2::LEFT_CENTER,
        &row.label,
        fonts::body(),
        ink,
        room,
    );
    if used + 6.0 > room {
        hit.on_hover_text(&row.label);
    }
    event
}
/// The background of a row: selected, hovered or focused. It keeps a small distance to the edges of a dock.
fn mark(ui: &Ui, rect: Rect, r: &Response, selected: bool) {
    let tk = Tokens::get(ui.ctx());
    let rect = rect.shrink2(vec2(Tokens::GUTTER, 0.0));
    if selected {
        ui.painter()
            .rect_filled(rect, Tokens::RADIUS, tk.accent_soft);
    } else if r.hovered() {
        ui.painter().rect_filled(rect, Tokens::RADIUS, tk.hover);
    }
    focus_ring(ui, rect, r);
}
/// One entry of a list with more than a name.
#[derive(Clone, Copy, Debug, Default)]
pub struct Entry<'a> {
    pub icon: &'a str,
    pub title: &'a str,
    /// Dim text: next to the title, or below it with `tall`.
    pub detail: &'a str,
    /// Dim text at the right, such as a shortcut.
    pub end: &'a str,
    pub selected: bool,
    pub tall: bool,
}
/// Draws an entry over the full width: one line, or a taller one with the detail on a second line.
pub fn entry(ui: &mut Ui, e: &Entry) -> Response {
    entry_with(ui, e, Sense::click())
}
/// `entry` that can also be dragged, with the `sense` for it.
pub fn entry_with(ui: &mut Ui, e: &Entry, sense: Sense) -> Response {
    let tk = Tokens::get(ui.ctx());
    let height = if e.tall { 48.0 } else { Tokens::CONTROL };
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), sense);
    let enabled = ui.is_enabled();
    r.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::ListItem, enabled, e.selected, e.title)
    });
    mark(ui, rect, &r, e.selected);
    let y = rect.center().y;
    let quiet = tk.text_dim;
    let ink = if enabled { tk.text } else { tk.text_dim };
    let icon = if e.selected { tk.accent } else { quiet };
    crate::base::icon_at(ui, pos2(rect.left() + 25.0, y), e.icon, icon);
    let (body, right) = (fonts::body(), pos2(rect.right() - 18.0, y));
    let end = line(
        ui,
        right,
        Align2::RIGHT_CENTER,
        e.end,
        body.clone(),
        quiet,
        200.0,
    );
    let left = rect.left() + 44.0;
    let room = right.x - end - 12.0 - left;
    if e.tall {
        let font = fonts::medium(ui.ctx(), Tokens::BODY);
        line(
            ui,
            pos2(left, y - 1.0),
            Align2::LEFT_BOTTOM,
            e.title,
            font,
            ink,
            room,
        );
        let small = egui::FontId::proportional(Tokens::SMALL);
        line(
            ui,
            pos2(left, y + 2.0),
            Align2::LEFT_TOP,
            e.detail,
            small,
            quiet,
            room,
        );
    } else {
        let used = line(
            ui,
            pos2(left, y),
            Align2::LEFT_CENTER,
            e.title,
            body.clone(),
            ink,
            room,
        );
        let at = pos2(left + used + 10.0, y);
        line(
            ui,
            at,
            Align2::LEFT_CENTER,
            e.detail,
            body,
            quiet,
            room - used - 10.0,
        );
    }
    r
}
#[cfg(test)]
pub(crate) mod test {
    use super::*;
    use egui::{Context, Event as Input, Modifiers, PointerButton, Pos2, RawInput};
    pub fn frame(ctx: &Context, events: Vec<Input>, f: impl FnMut(&mut Ui)) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0))),
            events,
            focused: true,
            ..Default::default()
        };
        // Tests do not use the texture data of the output.
        ctx.run_ui(input, f).textures_delta.clear();
    }
    pub fn press(pos: Pos2, pressed: bool) -> Vec<Input> {
        vec![
            Input::PointerMoved(pos),
            Input::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]
    }
    pub fn click(ctx: &Context, pos: Pos2, mut f: impl FnMut(&mut Ui)) {
        frame(ctx, vec![], &mut f);
        frame(ctx, press(pos, true), &mut f);
        frame(ctx, press(pos, false), &mut f);
    }
    #[test]
    fn row_parts_send_their_own_event() {
        let rows = [Row {
            id: "a".into(),
            label: "Sheet".into(),
            icon: "sheet".into(),
            depth: 0,
            open: Some(true),
            visible: Some(true),
            selected: true,
        }];
        let at = |x| {
            let (ctx, mut got) = (Context::default(), None);
            click(&ctx, pos2(x, 12.0), |ui| {
                got = ui
                    .scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(240.0, 300.0))),
                        |ui| list(ui, &rows),
                    )
                    .inner
                    .or(got.take());
            });
            got
        };
        assert_eq!(at(120.0), Some(Event::Select("a".into())));
        assert_eq!(at(15.0), Some(Event::Toggle("a".into())));
        assert_eq!(at(223.0), Some(Event::Eye("a".into())));
    }
}
