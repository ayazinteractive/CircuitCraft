//! The Library workspace: status bar, browser, properties, and the views in the middle.
use super::draft::Draft;
use super::{Library, PANES, Pane, Panel, Pick, Tool, apply, canvas, own, props, table};
use crate::parts_panel::{self, Scope};
use crate::state::AppState;
use cc_look::Tokens;
use cc_model::*;
use cc_ui::dock;
use cc_ui::shell::{Status, Tone};
use cc_ui::tree::{self, Row};
use egui::{Key, Stroke, UiBuilder};

fn rows(l: &Library, p: &Project) -> Vec<Row> {
    let query = l.query.trim().to_lowercase();
    let last = l.drafts.len().saturating_sub(1);
    let row = |id: String, label: String, selected| Row {
        id,
        label,
        icon: "component".into(),
        depth: 0,
        open: None,
        visible: None,
        selected,
    };
    // New parts and changed library parts are not in the project until they are saved.
    let new = l.drafts.iter().enumerate().filter(|(i, d)| {
        let known = d.id.is_some_and(|id| p.parts.contains_key(&id));
        !known && (d.dirty() || (*i == last && !d.builtin))
    });
    let mut out: Vec<Row> = new
        .map(|(i, d)| {
            let label = format!("{} (not saved)", d.part.name);
            row(format!("draft:{i}"), label, i == last)
        })
        .collect();
    out.extend(p.parts.iter().map(|(id, x)| {
        let d = l.drafts.iter().find(|d| d.id == Some(*id));
        let name = match d {
            Some(d) if d.dirty() => format!("{} (not saved)", d.part.name),
            _ => x.name.clone(),
        };
        let selected = l.drafts.last().is_some_and(|d| d.id == Some(*id));
        row(format!("part:{}", String::from(*id)), name, selected)
    }));
    out.retain(|r| r.label.to_lowercase().contains(&query));
    out
}
fn browse(l: &mut Library, p: &Project, id: &str) {
    match id.split_once(':') {
        Some(("draft", i)) => {
            let i = i.parse::<usize>().ok().filter(|i| *i < l.drafts.len());
            if let Some(i) = i {
                let d = l.drafts.remove(i);
                l.open(d);
            }
        }
        Some(("part", hex)) => {
            if let Ok(id) = PartId::try_from(hex.to_string()) {
                l.pick_id(p, id);
            }
        }
        _ => {}
    }
}
fn keys(ui: &egui::Ui, s: &mut AppState) {
    if ui.ctx().text_edit_focused() || egui::Popup::is_any_open(ui.ctx()) {
        return;
    }
    let hit = |k| ui.input(|i| i.key_pressed(k) && !i.modifiers.any());
    if hit(Key::Escape) {
        // One step back at a time, as in the schematic.
        let l = &mut s.library;
        if l.corner.take().is_none() && l.tool == Tool::Select {
            l.sel = None;
        } else if l.corner.is_none() {
            l.tool = Tool::Select;
        }
    }
    if s.prefs.take(ui.ctx(), "edit.delete") || hit(Key::Backspace) {
        apply(s, "part.delete");
    }
    if hit(Key::R) {
        apply(s, "part.rotate");
    }
    if hit(Key::F) {
        s.library.symbol.fitted = false;
        s.library.footprint.fitted = false;
    }
}
fn problem_rows(ui: &mut egui::Ui, problems: &[Finding]) {
    dock::section(ui, "Checks", |ui| {
        if problems.is_empty() {
            dock::note(ui, Tone::Good, "No problems found.");
        }
        for f in problems {
            let tone = match f.severity {
                Severity::Error => Tone::Error,
                Severity::Warning => Tone::Warning,
                Severity::Info => Tone::Plain,
            };
            dock::note(ui, tone, &f.message);
        }
    });
}
fn left(ui: &mut egui::Ui, s: &mut AppState, p: &Project, problems: &[Finding]) {
    let mut tab = usize::from(s.library.installed);
    if dock::tabs(ui, &["Project", "Installed"], &mut tab) && tab == 1 {
        dock::focus_filter(ui.ctx());
    }
    s.library.installed = tab == 1;
    let rest = ui.available_rect_before_wrap();
    let checks = if s.library.findings {
        (rest.height() * 0.4).min(48.0 + 40.0 * problems.len().max(1) as f32)
    } else {
        0.0
    };
    let (list, below) = rest.split_top_bottom_at_y(rest.bottom() - checks);
    ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
        if s.library.installed {
            installed(ui, s);
            return;
        }
        dock::filter(ui, "Filter parts", &mut s.library.query);
        let rows = rows(&s.library, p);
        if !rows.is_empty() {
            let (names, mut step) = (s.library.own.names().to_vec(), None);
            let hit = tree::list_with(ui, &rows, egui::Sense::click_and_drag(), |r, row| {
                let hex = row.id.strip_prefix("part:").map(str::to_string);
                if let Some(id) = hex.and_then(|x| PartId::try_from(x).ok()) {
                    let thing = own::Thing::Project(id);
                    step = own::offer(r, &row.label, thing, &names).or(step.take());
                }
            });
            if let Some(tree::Event::Select(id)) = hit {
                s.library.pick = Some(Pick::Row(id));
            }
            s.library.own.step = step.or(s.library.own.step.take());
        } else if s.library.query.trim().is_empty() {
            let text = "This project has no parts yet. Place one in the schematic or take one from the installed libraries.";
            if dock::empty(ui, text, Some("Show installed parts")) {
                s.library.installed = true;
            }
        } else {
            let text = format!("No part matches \"{}\".", s.library.query.trim());
            if dock::empty(ui, &text, Some("Clear the filter")) {
                s.library.query.clear();
            }
        }
    });
    if s.library.findings {
        ui.scope_builder(UiBuilder::new().max_rect(below), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("checks")
                .auto_shrink([false, false])
                .show(ui, |ui| problem_rows(ui, problems));
        });
    }
}
/// The installed and built-in parts; the selected one is read in the background and opened.
fn installed(ui: &mut egui::Ui, s: &mut AppState) {
    let mut browser = std::mem::take(&mut s.library.browser);
    browser.own = Some(s.library.own.names().to_vec());
    let add = parts_panel::list(ui, &mut browser, s, Scope::Installed);
    let l = &mut s.library;
    let id = browser.selected.as_ref().map(|r| r.id.clone());
    if id != l.asked {
        l.asked = id;
        if let Some(row) = browser.selected.clone() {
            let p = s.session.project().clone();
            l.opening
                .ask(ui.ctx(), move || parts_panel::load(&row, &p, None));
        }
    }
    if let Some(step) = browser.wanted.take() {
        l.own.step = Some(step);
    }
    if std::mem::take(&mut browser.open_preferences) {
        s.parts.open_preferences = true;
    }
    l.browser = browser;
    let shown = l.drafts.last().is_some_and(|d| d.builtin && !d.dirty());
    if add && shown && !l.opening.busy() {
        l.queued = Some("part.add".into());
    }
}
fn status(ui: &mut egui::Ui, s: &mut AppState, problems: &[Finding]) {
    let l = &mut s.library;
    let worst = problems.iter().map(|f| f.severity).max();
    let (tone, text) = match (worst, problems.len()) {
        (None, _) => (Tone::Good, "No problems".to_string()),
        (Some(Severity::Error), 1) => (Tone::Error, "1 problem".into()),
        (Some(Severity::Error), n) => (Tone::Error, format!("{n} problems")),
        (Some(_), 1) => (Tone::Warning, "1 warning".into()),
        (Some(_), n) => (Tone::Warning, format!("{n} warnings")),
    };
    let mut items = vec![Status {
        id: "checks".into(),
        text,
        tone,
    }];
    if let Some(d) = l.drafts.last() {
        let text = if d.builtin && !d.dirty() {
            "Library part"
        } else if d.dirty() || d.id.is_none() {
            "Not saved"
        } else {
            "Saved in the project"
        };
        items.push(Status {
            id: String::new(),
            text: text.into(),
            tone: Tone::Plain,
        });
    }
    let tabs: Vec<_> = PANES.iter().map(|x| (x.1.to_string(), None)).collect();
    let mut at = PANES.iter().position(|x| x.0 == l.pane).unwrap_or(0);
    if cc_ui::shell::status_bar(ui, &tabs, &mut at, &items).as_deref() == Some("checks") {
        l.findings = !l.findings;
    }
    let pane = PANES.get(at).map_or(Pane::Both, |x| x.0);
    if pane != l.pane {
        l.pane = pane;
        l.symbol.fitted = false;
        l.footprint.fitted = false;
    }
}
fn middle(ui: &mut egui::Ui, s: &mut AppState, p: &Project) {
    let rect = ui.available_rect_before_wrap();
    match s.library.pane {
        Pane::Pins => return table::show(ui, rect, s, p, false),
        Pane::Pads => return table::show(ui, rect, s, p, true),
        Pane::Symbol => canvas::show(ui, rect, &mut s.library, p, false),
        Pane::Footprint => canvas::show(ui, rect, &mut s.library, p, true),
        Pane::Both | Pane::Solid => {
            let solid = s.library.pane == Pane::Solid;
            let share = if solid { 2.0 / 3.0 } else { 1.0 };
            let (rect, body) = rect.split_left_right_at_fraction(share);
            let (symbol, footprint) = rect.split_left_right_at_fraction(0.5);
            canvas::show(ui, symbol, &mut s.library, p, false);
            canvas::show(ui, footprint, &mut s.library, p, true);
            let t = Tokens::get(ui.ctx());
            ui.painter()
                .vline(symbol.right(), symbol.y_range(), Stroke::new(1.0, t.border));
            if solid {
                let l = &mut s.library;
                // The wizard shows what it would make.
                let made = match &l.panel {
                    Panel::Wizard(w) => w.build().ok(),
                    _ => None,
                };
                let mut part = l.part();
                part.footprint = made.or(part.footprint);
                l.body.follow(&part);
                l.body.show(ui, body, true);
                ui.painter()
                    .vline(body.left(), body.y_range(), Stroke::new(1.0, t.border));
            }
        }
    }
    let zoom = [
        ("fit", "fit", "Fit (F)"),
        ("zoom_in", "zoom_in", "Zoom in"),
        ("zoom_out", "zoom_out", "Zoom out"),
    ];
    let l = &mut s.library;
    let factor = match cc_ui::shell::nav_bar(ui, rect, &zoom).as_deref() {
        Some("zoom_in") => 1.25,
        Some("zoom_out") => 0.8,
        Some(_) => {
            l.symbol.fitted = false;
            l.footprint.fitted = false;
            return;
        }
        None => return,
    };
    for v in [&mut l.symbol.view, &mut l.footprint.view] {
        v.scale = (v.scale * factor).clamp(1e-7, 1e-2);
    }
}

pub fn show(ui: &mut egui::Ui, s: &mut AppState) {
    let p = s.session.project().clone();
    s.library.sync(&p);
    keys(ui, s);
    match s.library.opening.poll() {
        Some(Ok(x)) => s.library.pick = Some(Pick::Part(Box::new(x))),
        Some(Err(e)) => s.fail(e),
        None => {}
    }
    let problems = s.library.problems(&p);
    status(ui, s, &problems);
    own::read(s);
    dock::left(ui, "library_left", |ui| {
        left(ui, s, &p, &problems);
        // A part of a library that is dropped here goes into the project.
        if let Some(own::Thing::Library(id)) =
            own::dropped(ui, |t| matches!(t, own::Thing::Library(_)))
        {
            s.library.own.step = Some(own::Step::add(&id));
        }
    });
    // The fields come before the views: text is committed before a click changes the selection.
    dock::right(ui, "library_right", |ui| props::show(ui, s, &p));
    dock::stage(ui, |ui| middle(ui, s, &p));
    match s.library.pick.take() {
        Some(Pick::Row(id)) => browse(&mut s.library, &p, &id),
        Some(Pick::Part(x)) => {
            s.library.open(Draft::builtin(&x.part));
            s.library.fits = x.fits;
            s.library.panel = Panel::Properties;
        }
        None => {}
    }
    if let Some(id) = s.library.queued.take() {
        apply(s, &id);
    }
    if let Some(step) = s.library.own.step.take() {
        own::run(s, step);
    }
}

#[cfg(test)]
mod tests {
    use super::super::draft::{self, Sel};
    use super::*;
    use cc_model::samples;
    use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
    fn frame(ctx: &egui::Context, s: &mut AppState, events: Vec<Event>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 700.0))),
            events,
            focused: true,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| show(ui, s)).textures_delta.clear();
    }
    fn button(pos: Pos2, pressed: bool) -> Vec<Event> {
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]
    }
    fn click(ctx: &egui::Context, s: &mut AppState, pos: Pos2) {
        frame(ctx, s, button(pos, true));
        frame(ctx, s, button(pos, false));
    }
    fn drag(ctx: &egui::Context, s: &mut AppState, a: Pos2, b: Pos2) {
        frame(ctx, s, button(a, true));
        for q in [a.lerp(b, 0.5), b] {
            frame(ctx, s, vec![Event::PointerMoved(q)]);
        }
        frame(ctx, s, button(b, false));
        frame(ctx, s, vec![]);
    }
    /// The divider project with its resistor open.
    fn start() -> (egui::Context, AppState) {
        let ctx = egui::Context::default();
        let mut s = AppState::new(cc_engine::Session::new(samples::divider()));
        frame(&ctx, &mut s, vec![]);
        let p = s.session.project().clone();
        s.library.pick_id(&p, samples::part_id("R"));
        frame(&ctx, &mut s, vec![]);
        frame(&ctx, &mut s, vec![]);
        (ctx, s)
    }
    // Between the docks and above the status bar, half of the width each.
    const SYMBOL: Rect = Rect {
        min: pos2(dock::LEFT + 4.0, 4.0),
        max: pos2(MIDDLE, 696.0 - cc_ui::shell::STATUS_BAR),
    };
    const FOOTPRINT: Rect = Rect {
        min: pos2(MIDDLE, 4.0),
        max: pos2(1196.0 - dock::RIGHT, 696.0 - cc_ui::shell::STATUS_BAR),
    };
    const MIDDLE: f32 = (dock::LEFT + 1200.0 - dock::RIGHT) / 2.0;
    #[test]
    fn dragging_a_pin_and_a_pad_is_one_undo_step_each() {
        let (ctx, mut s) = start();
        let old = s.library.part();
        let v = s.library.symbol.view;
        let to = old.pins[0].at + Pt::new(2 * draft::GRID, 0);
        let (a, b) = (v.to_screen(SYMBOL, old.pins[0].at), v.to_screen(SYMBOL, to));
        drag(&ctx, &mut s, a, b + vec2(2.0, 2.0));
        assert_eq!(s.library.part().pins[0].at, to);
        assert_eq!(s.library.sel, Some(Sel::Pin(0)));
        let v = s.library.footprint.view;
        let pad = |s: &AppState| s.library.part().footprint.unwrap().pads[1].at;
        let a = v.to_screen(FOOTPRINT, pad(&s));
        let b = v.to_screen(FOOTPRINT, Pt::mm(1.0, 0.5));
        drag(&ctx, &mut s, a, b);
        assert_eq!(pad(&s), Pt::mm(1.0, 0.5));
        assert_eq!(s.library.drafts.last().unwrap().undo.len(), 2);
        apply(&mut s, "edit.undo");
        apply(&mut s, "edit.undo");
        assert_eq!(s.library.part(), old);
    }
    #[test]
    fn rectangle_tool_draws_on_the_fine_grid() {
        let (ctx, mut s) = start();
        let old = s.library.part().drawings.len();
        assert!(super::super::action(&mut s, "tool.rect"));
        frame(&ctx, &mut s, vec![]);
        let v = s.library.symbol.view;
        let (a, b) = (
            Pt::new(draft::GRID, 0),
            Pt::new(2 * draft::GRID, draft::FINE * 5),
        );
        drag(&ctx, &mut s, v.to_screen(SYMBOL, a), v.to_screen(SYMBOL, b));
        let part = s.library.part();
        assert_eq!(part.drawings.len(), old + 1);
        assert_eq!(draft::outline(&part, Sel::Shape(old))[2], b);
    }
    #[test]
    fn typed_text_goes_to_its_own_item() {
        let (ctx, mut s) = start();
        let v = s.library.symbol.view;
        let pins = s.library.part().pins;
        let at = |i: usize| v.to_screen(SYMBOL, pins[i].at);
        click(&ctx, &mut s, at(0));
        assert_eq!(s.library.sel, Some(Sel::Pin(0)));
        frame(&ctx, &mut s, vec![]);
        // The Number field is the first row under the header.
        let field = pos2(1100.0, 8.0 + 38.0 + 11.0 + Tokens::CONTROL / 2.0);
        click(&ctx, &mut s, field);
        assert!(ctx.text_edit_focused());
        frame(&ctx, &mut s, vec![Event::Text("7".into())]);
        click(&ctx, &mut s, at(1));
        frame(&ctx, &mut s, vec![]);
        let now = s.library.part().pins;
        assert_eq!(s.library.sel, Some(Sel::Pin(1)));
        assert!(now[0].number.contains('7'), "{now:?}");
        assert_eq!(now[1], pins[1]);
        // A ribbon click arrives before the form is drawn, but runs after the commit.
        click(&ctx, &mut s, field);
        frame(&ctx, &mut s, vec![Event::Text("8".into())]);
        let ribbon = pos2(5.0, 695.0);
        frame(&ctx, &mut s, button(ribbon, true));
        super::super::action(&mut s, "part.pin");
        frame(&ctx, &mut s, button(ribbon, false));
        let now = s.library.part().pins;
        assert_eq!(now.len(), 3);
        assert!(now[1].number.contains('8'), "{now:?}");
    }
    #[test]
    fn arc_needs_a_third_point_and_goes_on_the_chosen_layer() {
        let (ctx, mut s) = start();
        let old = s.library.part().footprint.unwrap().drawings.len();
        s.library.layer = Some(draft::F_COURTYARD);
        apply(&mut s, "tool.arc");
        let v = s.library.footprint.view;
        let at = |x, y| v.to_screen(FOOTPRINT, Pt::mm(x, y));
        drag(&ctx, &mut s, at(-1.0, 1.0), at(1.0, 1.0));
        assert_eq!(s.library.part().footprint.unwrap().drawings.len(), old);
        click(&ctx, &mut s, at(0.0, 1.5));
        let f = s.library.part().footprint.unwrap();
        assert_eq!(f.drawings.len(), old + 1);
        assert_eq!(f.drawings[old].layer, draft::F_COURTYARD);
        let DrawingKind::Seg(Seg::Arc { a, mid, b }) = f.drawings[old].kind.clone() else {
            panic!("{:?}", f.drawings[old]);
        };
        assert_eq!(
            [a, mid, b],
            [Pt::mm(-1.0, 1.0), Pt::mm(0.0, 1.5), Pt::mm(1.0, 1.0)]
        );
        apply(&mut s, "tool.text");
        click(&ctx, &mut s, v.to_screen(FOOTPRINT, Pt::mm(0.0, -1.0)));
        assert_eq!(s.library.sel, Some(Sel::Art(old + 1)));
        assert_eq!(s.library.tool, Tool::Select);
    }
    fn press(ctx: &egui::Context, s: &mut AppState, key: Key) {
        let event = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        frame(ctx, s, vec![event]);
        for _ in 0..3 {
            frame(ctx, s, vec![]);
        }
    }
    #[test]
    fn pin_table_is_edited_with_the_keyboard() {
        let (ctx, mut s) = start();
        s.library.pane = Pane::Pins;
        s.library.cell = Some((0, 1));
        for _ in 0..3 {
            frame(&ctx, &mut s, vec![]);
        }
        assert_eq!(s.library.sel, Some(Sel::Pin(0)));
        // The text is selected, so typing replaces it.
        frame(&ctx, &mut s, vec![Event::Text("IN".into())]);
        press(&ctx, &mut s, Key::ArrowDown);
        assert_eq!(s.library.sel, Some(Sel::Pin(1)));
        frame(&ctx, &mut s, vec![Event::Text("OUT".into())]);
        press(&ctx, &mut s, Key::Enter);
        let pins = s.library.part().pins;
        assert_eq!(
            (pins[0].name.as_str(), pins[1].name.as_str()),
            ("IN", "OUT")
        );
        assert_eq!(pins.len(), 3, "Enter after the last row adds a pin");
        frame(&ctx, &mut s, vec![Event::Text("7".into())]);
        press(&ctx, &mut s, Key::ArrowUp);
        assert_eq!(s.library.part().pins[2].number, "7");
        s.library.pane = Pane::Pads;
        s.library.cell = Some((1, 7));
        for _ in 0..3 {
            frame(&ctx, &mut s, vec![]);
        }
        frame(&ctx, &mut s, vec![Event::Text("45".into())]);
        press(&ctx, &mut s, Key::ArrowUp);
        assert_eq!(
            s.library.part().footprint.unwrap().pads[1].rot,
            Angle(45_000)
        );
    }
    #[test]
    fn a_table_from_a_spreadsheet_becomes_pins_in_one_step() {
        let (ctx, mut s) = start();
        s.library.pane = Pane::Pins;
        s.library.cell = Some((0, 1));
        frame(&ctx, &mut s, vec![]);
        frame(
            &ctx,
            &mut s,
            vec![Event::Paste("1\tA\n2\tB\n3\tC\tin\tright".into())],
        );
        let names: Vec<_> = s.library.part().pins.into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["A", "B", "C"], "{:?}", s.notice);
        assert_eq!(s.library.drafts.last().unwrap().undo.len(), 1);
        frame(&ctx, &mut s, vec![Event::Paste("4\t\tx\tnowhere".into())]);
        assert!(
            s.notice
                .take()
                .unwrap()
                .starts_with("Nothing was pasted: Row 1")
        );
    }
    #[test]
    fn an_installed_row_opens_and_a_change_makes_a_copy() {
        let (ctx, mut s) = start();
        s.library.installed = true;
        s.library.browser.search_for("operational");
        for _ in 0..200 {
            frame(&ctx, &mut s, vec![]);
            if s.library.part().name == "OPAMP" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(s.library.drafts.last().unwrap().builtin);
        apply(&mut s, "part.pin");
        assert_eq!(s.library.part().name, "OPAMP copy");
        // The same row must not be read again over the change.
        for _ in 0..5 {
            frame(&ctx, &mut s, vec![]);
        }
        assert_eq!(s.library.part().name, "OPAMP copy");
    }
    #[test]
    fn list_is_filtered_and_every_state_draws() {
        let (ctx, mut s) = start();
        let p = s.session.project().clone();
        s.library.query = "v".into();
        let names: Vec<_> = rows(&s.library, &p).into_iter().map(|r| r.label).collect();
        assert_eq!(names, ["V"]);
        let v = String::from(samples::part_id("V"));
        browse(&mut s.library, &p, &format!("part:{v}"));
        assert_eq!(s.library.part().name, "V");
        for id in [
            "part.pad",
            "part.pin",
            "tool.line",
            "part.new",
            "part.pad",
            "part.import",
            "part.pins",
            "part.pads",
            "part.wizard",
        ] {
            apply(&mut s, id);
            frame(&ctx, &mut s, vec![]);
        }
        for pane in [Pane::Symbol, Pane::Footprint, Pane::Pins, Pane::Pads] {
            s.library.pane = pane;
            s.library.findings = true;
            frame(&ctx, &mut s, vec![]);
        }
        s.library.query.clear();
        let rows = rows(&s.library, &p);
        assert_eq!(rows[0].label, "New part (not saved)");
        assert!(rows[0].selected && rows.iter().any(|r| r.label == "V (not saved)"));
    }
}
