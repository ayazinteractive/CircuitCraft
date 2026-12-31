use cc_look::{Tokens, icons, text::t};
use egui::{Align2, FontId, Frame, Rect, ScrollArea, Sense, Shape, Stroke, Ui, pos2, vec2};
const ROW: f32 = 26.0;
const INDENT: f32 = 14.0;
const ICON: f32 = 16.0;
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
/// The panel frame: SolidCraft's card with rounded corners and a thin border.
pub(crate) fn card(tk: &Tokens) -> Frame {
    Frame::NONE
        .fill(tk.panel)
        .stroke(Stroke::new(1.0, tk.border))
        .corner_radius(Tokens::RADIUS_LG)
}
/// A 40 pt card header.
pub(crate) fn header(ui: &mut Ui, tk: &Tokens, icon: Option<&str>, title: &str) {
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), Tokens::HEADER), Sense::hover());
    let r = Tokens::RADIUS_LG;
    ui.painter().rect_filled(
        rect,
        egui::CornerRadius {
            nw: r,
            ne: r,
            sw: 0,
            se: 0,
        },
        tk.panel_header,
    );
    ui.painter()
        .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, tk.border));
    let mut x = rect.left() + 12.0;
    if let Some(icon) = icon {
        let at = Rect::from_center_size(pos2(x + 9.0, rect.center().y), vec2(18.0, 18.0));
        icons::paint(ui, at, icon, tk.accent);
        x += 26.0;
    }
    ui.painter().with_clip_rect(rect).text(
        pos2(x, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(Tokens::HEADING),
        tk.text,
    );
}
/// The Browser card floating over the canvas.
pub fn browser(ui: &mut Ui, title: &str, rows: &[Row]) -> Option<Event> {
    let tk = Tokens::get(ui.ctx());
    let mut event = None;
    card(&tk).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        header(ui, &tk, None, title);
        event = list(ui, rows);
    });
    event
}
/// Scrolling rows without a card, for use inside a window.
pub fn list(ui: &mut Ui, rows: &[Row]) -> Option<Event> {
    let tk = Tokens::get(ui.ctx());
    let mut event = None;
    ScrollArea::vertical()
        .id_salt("browser_rows")
        .auto_shrink([false, true])
        .show_rows(ui, ROW, rows.len(), |ui, range| {
            for row in rows.get(range).unwrap_or_default() {
                event = show_row(ui, &tk, row).or(event.take());
            }
        });
    event
}
fn show_row(ui: &mut Ui, tk: &Tokens, row: &Row) -> Option<Event> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let id = ui.scope_id().with(("row", &row.id));
    let hit = ui.interact(rect, id, Sense::click());
    hit.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::ListItem, true, row.selected, &row.label)
    });
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if row.selected {
        p.rect_filled(rect, 0.0, tk.accent_soft);
        p.rect_filled(
            Rect::from_min_size(rect.min, vec2(3.0, ROW)),
            0.0,
            tk.accent,
        );
    } else if hit.hovered() || hit.has_focus() {
        p.rect_filled(rect, 0.0, tk.panel_header);
    }
    let mut event = hit.clicked().then(|| Event::Select(row.id.clone()));
    let cell = |x: f32| Rect::from_center_size(pos2(x, rect.center().y), vec2(ICON, ICON));
    let mut x = rect.left() + 14.0 + row.depth as f32 * INDENT;
    if let Some(open) = row.open {
        let c = cell(x).center();
        let pts = if open {
            [vec2(-3.5, -2.0), vec2(0.0, 2.0), vec2(3.5, -2.0)]
        } else {
            [vec2(-2.0, -3.5), vec2(2.0, 0.0), vec2(-2.0, 3.5)]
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
    let mut right = rect.right() - 8.0;
    if let Some(visible) = row.visible {
        let eye = cell(rect.right() - 16.0);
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
    let clip = Rect::from_min_max(pos2(left, rect.top()), pos2(right.max(left), rect.bottom()));
    p.with_clip_rect(clip.intersect(p.clip_rect())).text(
        pos2(left, rect.center().y),
        Align2::LEFT_CENTER,
        &row.label,
        FontId::proportional(Tokens::BODY),
        if hidden { tk.text_dim } else { tk.text },
    );
    event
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
            click(&ctx, pos2(x, 55.0), |ui| {
                got = ui
                    .scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(240.0, 300.0))),
                        |ui| browser(ui, "Browser", &rows),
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
