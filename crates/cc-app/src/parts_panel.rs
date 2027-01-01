//! Library browser shared by the Schematic and Library workspaces.
mod chooser;
mod find;
pub(crate) use chooser::{Chooser, chooser};
pub(crate) use find::{Family, Latest, Loaded, Row, Scope, builtin, field, load};

use crate::state::AppState;
use cc_canvas::{board, board3d, schematic};
use cc_library::Marks;
use cc_look::{Tokens, icons};
use cc_model::*;
use cc_ui::{dock, forms};
use egui::{
    Align, Align2, FontId, Key, Layout, Modifiers, Popup, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, UiBuilder, pos2, vec2,
};
use std::sync::Arc;

/// What the user asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Place this part: "Library:Symbol", a built-in name or a project part id, with the chosen footprint.
    Place {
        part: String,
        footprint: Option<String>,
    },
}
const ROW: f32 = 42.0;
/// Packages to choose from; `Query` finds them in the names and the filters.
const PACKAGES: [&str; 13] = [
    "Any", "0402", "0603", "0805", "1206", "SOT-23", "SOIC", "SSOP", "QFP", "QFN", "DFN", "BGA",
    "DIP",
];

/// The shared index of installed libraries, as the panels show it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Libraries {
    Loading,
    /// Nothing was found, or the folders could not be read.
    Missing,
    Ready,
}
pub(crate) fn libraries(s: &AppState) -> Libraries {
    match cc_library::shared() {
        x if x.has_installed() => Libraries::Ready,
        _ if s.libraries.busy() => Libraries::Loading,
        _ => Libraries::Missing,
    }
}

#[derive(Default)]
pub struct PartsPanel {
    /// Set where rows have a menu and can be dragged: the names of the user's own libraries.
    pub(crate) own: Option<Vec<String>>,
    /// What was chosen in the menu of a row.
    pub(crate) wanted: Option<crate::library::Step>,
    /// The user wants to make the part that was not found.
    make: bool,
    /// The user asked for Preferences; the shell opens them and clears this.
    pub open_preferences: bool,
    query: String,
    family: Option<Family>,
    rows: Vec<Row>,
    /// What `rows` was asked for.
    asked: Option<find::Request>,
    search: Latest<Vec<Row>>,
    pub(crate) selected: Option<Row>,
    /// Favorite and recent parts, as last read or changed.
    marks: Option<Marks>,
    /// Only favorites are listed.
    favorites: bool,
    /// The fields for package and pins are open.
    narrow: bool,
    /// Index into `PACKAGES`.
    package: usize,
    /// "8" or "8-16".
    pins: String,
    /// The footprint the user picked for the selected part.
    footprint: Option<String>,
    shown: Option<(String, Option<String>, u64)>,
    loader: Latest<Result<Loaded, String>>,
    preview: Option<Result<Loaded, String>>,
    chooser: Chooser,
    symbol: schematic::State,
    board: board::State,
    body: Body,
    /// Where the search field was drawn: its keys also move through the list.
    field: Option<Rect>,
    /// The last click was in the list, so the arrow keys belong to it.
    active: bool,
    reveal: bool,
}
impl PartsPanel {
    fn marks(&mut self) -> &Marks {
        let read = || marks_file().map_or_else(Marks::default, |f| Marks::load(&f));
        self.marks.get_or_insert_with(read)
    }
    /// Changes the marks. The file is read again first: another window or panel may have changed it.
    fn mark(&mut self, change: impl FnOnce(&mut Marks)) {
        let file = marks_file();
        if file.is_some() {
            self.marks = None;
        }
        let mut marks = self.marks().clone();
        change(&mut marks);
        // Losing a favorite is no reason to stop somebody at work.
        let _ = file.map(|f| marks.save(&f));
        self.marks = Some(marks);
        self.asked = None;
    }
    /// The search with the package and the pins from their fields.
    fn whole_query(&self) -> String {
        let mut out = self.query.trim().to_lowercase();
        if let Some(p) = PACKAGES.get(self.package).filter(|_| self.package > 0) {
            out += &format!(" package:{p}");
        }
        let pins = self.pins.replace(' ', "");
        if !pins.is_empty() {
            out += &format!(" pins:{pins}");
        }
        out
    }
    fn narrowed(&self) -> bool {
        self.package > 0 || !self.pins.trim().is_empty()
    }
    #[cfg(test)]
    pub(crate) fn search_for(&mut self, query: &str) {
        self.query = query.into();
    }
    pub(crate) fn select(&mut self, row: Option<Row>) {
        if self.selected.as_ref().map(|x| &x.id) != row.as_ref().map(|x| &x.id) {
            self.footprint = None;
        }
        self.selected = row;
    }
    fn update(&mut self, ctx: &egui::Context, s: &AppState, scope: Scope) {
        let only = self.favorites.then(|| self.marks().favorites.clone());
        let request = find::Request {
            query: self.whole_query(),
            family: self.family,
            only,
            scope,
            ready: cc_library::shared().entries.len(),
            revision: s.session.revision(),
        };
        if self.asked.as_ref() != Some(&request) {
            let (project, recent) = (s.session.project().clone(), self.marks().recent.clone());
            self.asked = Some(request.clone());
            self.search.ask(ctx, move || {
                find::rows(&request, &project, &recent, Some(&*cc_library::shared()))
            });
        }
        if let Some(rows) = self.search.poll() {
            self.rows = rows;
            let keep = |x: &Row| self.rows.iter().any(|r| r.id == x.id);
            if !self.selected.as_ref().is_some_and(keep) {
                // Enter takes the best match, so it is selected while typing.
                let narrowed =
                    !self.query.trim().is_empty() || self.family.is_some() || self.narrowed();
                let first = self.rows.first().filter(|_| narrowed).cloned();
                self.select(first);
            }
            self.reveal = true;
        }
    }
    fn update_preview(&mut self, ctx: &egui::Context, s: &AppState) {
        let want = self
            .selected
            .as_ref()
            .map(|x| (x.id.clone(), self.footprint.clone(), s.session.revision()));
        if self.shown != want {
            self.shown = want;
            match self.selected.clone() {
                Some(row) => {
                    let (p, footprint) = (s.session.project().clone(), self.footprint.clone());
                    self.loader
                        .ask(ctx, move || find::load(&row, &p, footprint.as_deref()));
                }
                None => {
                    self.loader = Latest::default();
                    self.preview = None;
                }
            }
        }
        if let Some(x) = self.loader.poll() {
            self.body.set(x.as_ref().ok().map(|x| &x.part));
            self.preview = Some(x);
            self.symbol.fitted = false;
            self.board.fitted = false;
        }
    }
    /// Arrow keys and Enter, while the search field or the list has the keyboard.
    fn keys(&mut self, ui: &Ui) -> bool {
        let focus = ui.memory(|m| m.focused());
        let mine = match focus.and_then(|id| ui.ctx().read_response(id)) {
            Some(r) => self
                .field
                .is_some_and(|f| f.expand(2.0).contains_rect(r.rect)),
            None => self.active && focus.is_none(),
        };
        if !mine || Popup::is_any_open(ui.ctx()) {
            return false;
        }
        let count = |key| ui.input_mut(|i| i.count_and_consume_key(Modifiers::NONE, key));
        let down = count(Key::ArrowDown) + 8 * count(Key::PageDown);
        let up = count(Key::ArrowUp) + 8 * count(Key::PageUp);
        if down + up > 0 && !self.rows.is_empty() {
            let at = self.index();
            let last = self.rows.len() - 1;
            let next = match at {
                Some(i) => (i + down).saturating_sub(up).min(last),
                None => 0,
            };
            let row = self.rows.get(next).cloned();
            self.select(row);
            self.reveal = true;
        }
        self.index().is_some() && count(Key::Enter) > 0
    }
    fn index(&self) -> Option<usize> {
        let id = &self.selected.as_ref()?.id;
        self.rows.iter().position(|r| r.id == *id)
    }
}

/// Search, results and a preview of the symbol and the footprint, for a dock.
pub fn show(ui: &mut Ui, s: &mut AppState) -> Option<Event> {
    // Taken out, because the preview and the commands need the rest of the state.
    let mut panel = std::mem::take(&mut s.parts);
    let event = draw(ui, &mut panel, s);
    s.parts = panel;
    event
}
fn draw(ui: &mut Ui, panel: &mut PartsPanel, s: &mut AppState) -> Option<Event> {
    let area = ui.available_rect_before_wrap();
    let thumb = (area.width() / 2.0 - 16.0).clamp(80.0, 140.0);
    let below = match panel.selected {
        Some(_) => (thumb + 150.0).min(area.height() * 0.6),
        None => 0.0,
    };
    let (top, bottom) = area.split_top_bottom_at_y(area.bottom() - below);
    let mut place = ui
        .scope_builder(UiBuilder::new().max_rect(top), |ui| {
            list(ui, panel, s, Scope::All)
        })
        .inner;
    if std::mem::take(&mut panel.make) {
        s.go = Some(crate::state::Workspace::Library);
        crate::library::action(s, "part.new");
        crate::library::action(s, "part.wizard");
    }
    panel.update_preview(ui.ctx(), s);
    if panel.selected.is_some() && bottom.height() > 40.0 {
        ui.scope_builder(UiBuilder::new().max_rect(bottom), |ui| {
            place |= preview(ui, panel);
        });
    }
    let part = panel.selected.as_ref().filter(|_| place)?.id.clone();
    panel.mark(|m| m.used(&part));
    Some(Event::Place {
        part,
        footprint: panel.footprint.clone(),
    })
}

/// Search field, family filters and results. `true`: Enter or a double click on the selected row.
pub(crate) fn list(ui: &mut Ui, panel: &mut PartsPanel, s: &AppState, scope: Scope) -> bool {
    let tk = Tokens::get(ui.ctx());
    let state = libraries(s);
    let mut open = panel.keys(ui);
    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
    let r = ui.scope(|ui| dock::filter(ui, "Search parts", &mut panel.query));
    let field = r.response.rect;
    padded(ui, |ui| {
        ui.spacing_mut().interact_size.y = 20.0;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding = vec2(7.0, 2.0);
            for f in Family::ALL {
                if chip(ui, &tk, f.label(), f.hint(), panel.family == Some(f)) {
                    panel.family = (panel.family != Some(f)).then_some(f);
                }
            }
            if chip(ui, &tk, "Favorites", "Only favorite parts", panel.favorites) {
                panel.favorites = !panel.favorites;
            }
            let open = panel.narrow || panel.narrowed();
            if chip(
                ui,
                &tk,
                "Package, pins",
                "Search by package and number of pins, such as 8 or 8-16",
                open,
            ) {
                panel.narrow = !open;
                if open {
                    panel.package = 0;
                    panel.pins.clear();
                }
            }
        });
        if panel.narrow || panel.narrowed() {
            forms::choice_row(ui, "Package", &PACKAGES, &mut panel.package);
            forms::text_row(ui, "Pins", &mut panel.pins);
        }
    });
    panel.field = Some(field);
    panel.update(ui.ctx(), s, scope);
    status(ui, panel, state, &tk);

    // Only while nothing is searched or selected: then it is in nobody's way.
    let state = match state {
        Libraries::Missing if panel.selected.is_some() || !panel.query.is_empty() => {
            Libraries::Ready
        }
        state => state,
    };
    let note = if state == Libraries::Missing {
        130.0
    } else {
        0.0
    };
    if panel.rows.is_empty() && !panel.search.busy() {
        let hint = if panel.query.trim().is_empty() {
            "No part belongs to this filter.".to_string()
        } else {
            format!("No part matches \"{}\".", panel.query.trim())
        };
        let hint = if panel.favorites && panel.marks().favorites.is_empty() {
            "There are no favorites yet. Select a part and choose Favorite below it.".into()
        } else {
            hint
        };
        if dock::empty(ui, &hint, Some("Clear the search")) {
            panel.query.clear();
            panel.pins.clear();
            (panel.family, panel.package, panel.favorites) = (None, 0, false);
        }
        if scope == Scope::All && !panel.query.trim().is_empty() {
            let text = "You can make it yourself: type the sizes and the pins from its datasheet.";
            panel.make |= dock::empty(ui, text, Some("Make a new part"));
        }
    } else {
        let height = (ui.available_height() - note).max(ROW);
        open |= results(ui, panel, height);
    }
    if state == Libraries::Missing {
        let text = match &s.libraries.problem {
            Some(e) => format!("The installed libraries were not read: {e} The parts that come with CircuitCraft still work."),
            None => "These parts come with CircuitCraft. Thousands more appear here when KiCad is installed.".into(),
        };
        if dock::empty(ui, &text, Some("Open Preferences")) {
            panel.open_preferences = true;
        }
    }
    open
}
fn padded<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(12, 0))
        .show(ui, body)
        .inner
}
/// How many parts match, or what is still going on.
fn status(ui: &mut Ui, panel: &PartsPanel, state: Libraries, tk: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect.shrink2(vec2(12.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            let small = |t: String| RichText::new(t).size(Tokens::SMALL).color(tk.text_dim);
            if state == Libraries::Loading {
                ui.add(egui::Spinner::new().size(12.0));
                ui.label(small("Reading the installed libraries…".into()));
                return;
            }
            let n = panel.rows.len();
            let unit = if n == 1 { "part" } else { "parts" };
            ui.label(small(format!("{} {unit}", thousands(n))));
            let bad = cc_library::shared().problems.len();
            if bad > 0 {
                let text = RichText::new(format!("{} not read", cc_look::text::count(bad, "file")))
                    .size(Tokens::SMALL)
                    .color(tk.warning);
                ui.label(text).on_hover_ui(|ui| {
                    for x in cc_library::shared().problems.iter().take(12) {
                        ui.label(x);
                    }
                });
            }
        },
    );
}
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
fn chip(ui: &mut Ui, tk: &Tokens, label: &str, hint: &str, on: bool) -> bool {
    let (fill, ink) = if on {
        (tk.accent_soft, tk.text)
    } else {
        (egui::Color32::TRANSPARENT, tk.text_dim)
    };
    let text = RichText::new(label).size(Tokens::SMALL).color(ink);
    let r = ui.add(
        egui::Button::new(text)
            .fill(fill)
            .stroke(Stroke::new(1.0, if on { tk.accent } else { tk.border }))
            .corner_radius(10)
            .wrap_mode(egui::TextWrapMode::Extend)
            .min_size(vec2(24.0, 20.0)),
    );
    let r = r.on_hover_text(hint);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, hint));
    r.clicked()
}
/// One line, cut with an ellipsis.
fn line(ui: &Ui, text: &str, size: f32, color: egui::Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.replace('\n', " "),
        FontId::proportional(size),
        color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}
fn results(ui: &mut Ui, panel: &mut PartsPanel, height: f32) -> bool {
    let tk = Tokens::get(ui.ctx());
    let (mut open, mut pick) = (false, None);
    let target = panel.index().filter(|_| panel.reveal);
    let area = ScrollArea::vertical()
        .id_salt("part_rows")
        .max_height(height)
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, view| {
            ui.set_height(ROW * panel.rows.len() as f32);
            let origin = ui.max_rect().min;
            let row_rect = |i: usize| {
                let min = pos2(origin.x, origin.y + i as f32 * ROW);
                Rect::from_min_size(min, vec2(ui.max_rect().width(), ROW))
            };
            if let Some(i) = target {
                ui.scroll_to_rect_animation(
                    row_rect(i),
                    None,
                    egui::style::ScrollAnimation::none(),
                );
            }
            let first = (view.top() / ROW).max(0.0) as usize;
            let last = ((view.bottom() / ROW).ceil().max(0.0) as usize).min(panel.rows.len());
            for i in first..last {
                let Some(row) = panel.rows.get(i) else { break };
                let selected = panel.selected.as_ref().is_some_and(|x| x.id == row.id);
                let sense = match &panel.own {
                    Some(_) => Sense::click_and_drag(),
                    None => Sense::click(),
                };
                let r = show_row(ui, &tk, row, row_rect(i), selected, sense);
                if let Some(own) = &panel.own {
                    let thing = crate::library::Thing::Library(row.id.clone());
                    let step = crate::library::offer(&r, &row.name, thing, own);
                    panel.wanted = step.or(panel.wanted.take());
                }
                if r.clicked() {
                    pick = Some(row.clone());
                }
                open |= r.double_clicked();
            }
        });
    // A press anywhere decides whether the arrow keys belong to the list.
    if let Some(at) = ui.input(|i| {
        i.pointer
            .primary_pressed()
            .then(|| i.pointer.interact_pos())
    }) {
        panel.active = at.is_some_and(|p| area.inner_rect.contains(p));
    }
    panel.reveal = false;
    if pick.is_some() {
        panel.select(pick);
    }
    open
}
fn show_row(
    ui: &Ui,
    tk: &Tokens,
    row: &Row,
    rect: Rect,
    selected: bool,
    sense: Sense,
) -> egui::Response {
    let r = ui.interact(rect, ui.scope_id().with(&row.id), sense);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &row.name));
    let p = ui.painter();
    if selected {
        p.rect_filled(
            rect.shrink2(vec2(Tokens::GUTTER, 0.0)),
            Tokens::RADIUS,
            tk.accent_soft,
        );
    } else if r.hovered() || r.has_focus() {
        p.rect_filled(
            rect.shrink2(vec2(Tokens::GUTTER, 0.0)),
            Tokens::RADIUS,
            tk.hover,
        );
    }
    let (left, right) = (rect.left() + 18.0, rect.right() - 18.0);
    let (y1, y2) = (rect.top() + 5.0, rect.top() + 23.0);
    let small = Tokens::SMALL;
    let end = |text: &str, y: f32, max: f32| {
        let g = line(ui, text, small, tk.text_dim, max);
        let x = right - g.size().x;
        p.galley(pos2(x, y + 1.0), g, tk.text_dim);
        x - 8.0
    };
    let unit = if row.pins == 1 { "pin" } else { "pins" };
    let x = end(&format!("{} {unit}", row.pins), y1, 60.0);
    p.galley(
        pos2(left, y1),
        line(ui, &row.name, Tokens::BODY, tk.text, x - left),
        tk.text,
    );
    let x = end(&row.library, y2 - 1.0, rect.width() * 0.45);
    let note = line(ui, &row.note, small, tk.text_dim, x - left);
    p.galley(pos2(left, y2), note, tk.text_dim);
    let r = r.on_hover_ui(|ui| {
        ui.strong(&row.name);
        if !row.note.is_empty() {
            ui.label(&row.note);
        }
        ui.weak(&row.library);
    });
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The selected part: pictures, footprint and Place. `true`: Place was clicked.
fn preview(ui: &mut Ui, panel: &mut PartsPanel) -> bool {
    let tk = Tokens::get(ui.ctx());
    let rect = ui.max_rect();
    ui.painter()
        .hline(rect.x_range(), rect.top(), Stroke::new(1.0, tk.border));
    let mut place = false;
    let inner = rect.shrink2(vec2(12.0, 8.0));
    ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
        let Some(row) = panel.selected.clone() else {
            return;
        };
        let width = ui.available_width();
        let draw_line = |ui: &mut Ui, text: &str, size, color| {
            let (r, resp) = ui.allocate_exact_size(vec2(width, size + 5.0), Sense::hover());
            let g = line(ui, text, size, color, width);
            ui.painter().galley(r.min, g, color);
            resp
        };
        draw_line(ui, &row.name, Tokens::HEADING, tk.text);
        let note = if row.note.is_empty() {
            &row.library
        } else {
            &row.note
        };
        draw_line(ui, note, Tokens::SMALL, tk.text_dim).on_hover_text(note);
        let part = panel.preview.as_ref().and_then(|x| x.as_ref().ok());
        if let Some(units) = part.and_then(|x| x.part.units_text()) {
            draw_line(ui, &units, Tokens::SMALL, tk.text_dim);
        }
        let foot = 2.0 * Tokens::CONTROL + 12.0;
        let (pictures, _) = ui.allocate_exact_size(
            vec2(width, (ui.available_height() - foot).max(40.0)),
            Sense::hover(),
        );
        let third = (pictures.width() - 16.0) / 3.0;
        let part = |i: f32| {
            let min = pictures.min + vec2(i * (third + 8.0), 0.0);
            Rect::from_min_size(min, vec2(third, pictures.height()))
        };
        match &panel.preview {
            // The previous pictures stay while the next part loads.
            Some(Ok(x)) => {
                let right = Rect::from_min_max(part(1.0).min, part(2.0).max);
                symbol_picture(ui, part(0.0), &x.part, &mut panel.symbol);
                if x.part.footprint.is_some() {
                    footprint_picture(ui, part(1.0), &x.part, &mut panel.board);
                    panel.body.show(ui, part(2.0), false);
                } else {
                    let text = match x.fits.len() {
                        0 => "No footprint chosen".to_string(),
                        n => format!("No footprint chosen, {n} fit"),
                    };
                    message(ui, right, &text, tk.text_dim);
                }
            }
            Some(Err(e)) => message(ui, pictures, e, tk.error),
            None if panel.loader.busy() => {
                let at = Rect::from_center_size(pictures.center(), vec2(18.0, 18.0));
                ui.put(at, egui::Spinner::new());
            }
            None => message(ui, pictures, "The part could not be shown.", tk.text_dim),
        }
        let loaded = panel.preview.as_ref().and_then(|x| x.as_ref().ok());
        let now = panel
            .footprint
            .clone()
            .or_else(|| Some(loaded?.footprint.clone()))
            .unwrap_or_default();
        let fits = loaded.map_or(&[][..], |x| &x.fits);
        let prefix = loaded.map_or("", |x| &x.part.prefix);
        if let Some(f) = chooser(ui, &mut panel.chooser, (&row.id, prefix), &now, fits) {
            panel.footprint = Some(f);
        }
        let datasheet = loaded.map_or(String::new(), |x| x.datasheet.clone());
        ui.horizontal(|ui| {
            place = forms::push_button(ui, "Place", true);
            let on = panel.marks().favorites.contains(&row.id);
            let hint = "Keep this part among the favorites";
            if chip(ui, &tk, "Favorite", hint, on) {
                panel.mark(|m| m.toggle(&row.id));
            }
            if web(&datasheet) {
                ui.hyperlink_to("Datasheet", &datasheet)
                    .on_hover_text(&datasheet);
            }
        });
    });
    place
}
/// Library files are not trusted: only plain web links are opened.
pub(crate) fn web(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}
fn message(ui: &mut Ui, rect: Rect, text: &str, color: egui::Color32) {
    let tk = Tokens::get(ui.ctx());
    ui.painter().rect_filled(rect, Tokens::RADIUS, tk.canvas);
    if rect.width() > 200.0 {
        // A view of its own, not a small picture in a dock.
        return dock::placeholder(ui, rect, "view3d", text, tk.accent);
    }
    let font = FontId::proportional(Tokens::SMALL);
    let g = ui
        .painter()
        .layout(text.into(), font, color, rect.width() - 16.0);
    let at = Align2::CENTER_CENTER.align_size_within_rect(g.size(), rect.shrink(4.0));
    ui.painter_at(rect).galley(at.min, g, color);
}
/// The part placed once at the origin, so the views look exactly like the schematic and the board.
pub(crate) fn scene(part: &Part) -> Project {
    use std::collections::BTreeMap;
    let mut fields = part.fields.clone();
    fields.retain(|k, _| k.eq_ignore_ascii_case("value"));
    let symbol = Symbol {
        unit: 0,
        part: PartId(0),
        designator: format!("{}?", part.prefix),
        at: Pt::default(),
        rot: Angle(0),
        mirror: false,
        fields,
        spice_override: None,
    };
    let placed = part.footprint.clone().map(|footprint| Placed {
        symbol: None,
        designator: String::new(),
        footprint,
        at: Pt::default(),
        rot: Angle(0),
        back: false,
        locked: true,
        nets: BTreeMap::new(),
        not_fitted: false,
        value: String::new(),
    });
    let sheet = Sheet {
        symbols: BTreeMap::from([(SymbolId(0), symbol)]),
        ..Default::default()
    };
    Project {
        sheets: BTreeMap::from([(SheetId(0), sheet)]),
        parts: BTreeMap::from([(PartId(0), part.clone())]),
        board: Some(Board {
            footprints: placed.map(|f| (FootprintId(0), f)).into_iter().collect(),
            ..Default::default()
        }),
        ..Default::default()
    }
}
/// The canvases draw; a cover on top keeps clicks and drags away from them.
fn picture(ui: &mut Ui, rect: Rect, name: &str, body: impl FnOnce(&mut Ui)) {
    ui.scope_builder(UiBuilder::new().max_rect(rect).id_salt(name), |ui| {
        ui.shrink_clip_rect(rect);
        body(ui);
    });
    let r = ui.interact(
        rect,
        ui.scope_id().with(("picture", name)),
        Sense::click_and_drag(),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
}
pub(crate) fn symbol_picture(ui: &mut Ui, rect: Rect, part: &Part, state: &mut schematic::State) {
    let drawn = scene(part);
    state.grid_off = true;
    picture(ui, rect, "Symbol", |ui| {
        schematic::show(ui, &drawn, SheetId(0), state);
    });
}
pub(crate) fn footprint_picture(ui: &mut Ui, rect: Rect, part: &Part, state: &mut board::State) {
    let drawn = scene(part);
    state.hide_grid = true;
    picture(ui, rect, "Footprint", |ui| {
        board::show(ui, &drawn, state);
    });
}
/// The 3D body of a footprint on a piece of board.
#[derive(Default)]
pub(crate) struct Body {
    of: Option<Footprint>,
    /// The view compares by address, so one project is kept for as long as the part is the same.
    scene: Option<Arc<Project>>,
    state: board3d::State,
}
impl Body {
    /// As `set`, for a part that may be the same as before.
    pub fn follow(&mut self, part: &Part) {
        if self.of != part.footprint {
            self.of.clone_from(&part.footprint);
            self.set(Some(part));
        }
    }
    pub fn set(&mut self, part: Option<&Part>) {
        self.scene = part.filter(|x| x.footprint.is_some()).map(|part| {
            let mut p = scene(part);
            let pads = part.footprint.iter().flat_map(|f| &f.pads);
            let mut around: Vec<Pt> = pads.flat_map(cc_library::shape::pad_ring).collect();
            let drawn = part.footprint.iter().flat_map(|f| &f.drawings);
            around.extend(drawn.flat_map(|d| cc_library::shape::points(&d.kind)));
            if let (Some((a, b)), Some(board)) = (cc_library::shape::bounds(&around), &mut p.board)
            {
                let rim = Pt::mm(0.5, 0.5);
                let (a, b) = (a - rim, b + rim);
                let outer = vec![a, Pt { x: b.x, y: a.y }, b, Pt { x: a.x, y: b.y }];
                let holes = Vec::new();
                board.outline.push(Drawing {
                    layer: EDGE,
                    width: Nm(0),
                    kind: DrawingKind::Poly(Poly { outer, holes }),
                });
            }
            Arc::new(p)
        });
        self.state.fit = true;
    }
    /// `live`: the mouse turns it.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, live: bool) {
        let Some(scene) = &self.scene else {
            let tk = Tokens::get(ui.ctx());
            message(ui, rect, "No footprint", tk.text_dim);
            return;
        };
        self.state.locate = Some(cc_library::model_file);
        let state = &mut self.state;
        if live {
            let area = UiBuilder::new().max_rect(rect).id_salt("3D body");
            ui.scope_builder(area, |ui| board3d::show(ui, scene, state));
        } else {
            picture(ui, rect, "3D body", |ui| board3d::show(ui, scene, state));
        }
    }
}
/// None in tests: they must not touch the user's favorites.
fn marks_file() -> Option<std::path::PathBuf> {
    cc_library::marks_file().filter(|_| !cfg!(test))
}
/// A small icon inside a control.
pub(crate) fn mark(ui: &Ui, center: egui::Pos2, icon: &str, color: egui::Color32) {
    icons::paint(
        ui,
        Rect::from_center_size(center, vec2(12.0, 12.0)),
        icon,
        color,
    );
}

#[cfg(test)]
mod tests;
