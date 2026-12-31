//! The schematic canvas: draws a sheet and turns the pointer into events. Never changes the model.
mod draw;
mod geom;
mod labels;
#[cfg(test)]
mod tests;

use crate::View;
use cc_look::{EdaTokens, Tokens};
use cc_model::*;
use draw::{Marks, Pen};
use egui::{CursorIcon, FontId, Key, PointerButton, Pos2, Sense, Stroke};
pub use geom::all_items;
use geom::{
    anchor, banded, bounds, child_at, connects, drawing_points, edge, hit, moved, paper_area,
    push_way, snap, snap_connect,
};
use labels::Scene;
use std::collections::BTreeSet;
use std::sync::Arc;

/// Grid step: 50 mil.
pub const GRID: i64 = 1_270_000;

#[derive(Clone, Debug, Default)]
pub struct State {
    pub view: View,
    pub selected: Vec<Item>,
    /// The sheet the application shows
    pub sheet: SheetId,
    /// The use of that sheet whose names are shown, when it is used more than once; `None` is the first one
    pub channel: Option<SheetId>,
    /// Parts that have fields of their own in the channel on view
    pub differs: BTreeSet<SymbolId>,
    /// The new sheet box is another use of this sheet
    pub same_as: Option<SheetId>,
    /// Active tool: "select" "wire" "place" "no_connect" "sheet" "port" "text" "line" "rectangle" "paste"; any
    /// other name acts like "select"
    pub tool: String,
    /// The wire or line being drawn, or the first corner of a new box
    pub draft: Vec<Pt>,
    /// The part to place
    pub ghost: Option<PartId>,
    /// Its definition, needed when the project does not hold the part yet
    pub ghost_part: Option<Part>,
    pub ghost_rot: Angle,
    /// The unit of it that comes next, 0 for the whole part, and the component it belongs to if there is one already
    pub ghost_unit: u8,
    pub ghost_name: Option<String>,
    /// Only the units this component still lacks, then the tool ends
    pub ghost_rest: bool,
    /// Where the application got the ghost: its library id, and the footprint chosen for it
    pub source: Option<(String, Option<String>)>,
    /// What the tool "paste" shows at the pointer: the root sheet of this project, top left at the origin
    pub ghost_sheet: Option<Arc<Project>>,
    pub fitted: bool,
    /// Fits the whole page instead of the drawing on it.
    pub page: bool,
    /// A point to bring into view, once
    pub reveal: Option<Pt>,
    pub grid_off: bool,
    /// Is the ERC findings list open?
    pub findings: bool,
    /// Name for the sheet or port, the text, or the clipboard about to be placed
    pub name: String,
    /// The menu the application opens at the pointer; empty for none
    pub menu: String,
    /// Where the pointer is on the sheet
    pub cursor: Option<Pt>,
    /// The canvas, for `Context::read_response`
    pub widget: Option<egui::Id>,
    /// The view of the last fit and the space it was made for
    fit: Option<(egui::Vec2, View)>,
    scene: Option<Scene>,
    ghost_scene: Option<Scene>,
    drag: Option<Drag>,
    /// The wire bends the other way.
    flip: bool,
}
#[derive(Clone, Debug)]
enum Drag {
    /// The items move together; `at` is the point of the grabbed one that stays on the grid.
    Items {
        items: BTreeSet<Item>,
        at: Pt,
        from: Pt,
    },
    Band {
        from: Pt,
        add: bool,
    },
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Select(Option<Item>),
    /// The complete new selection
    SelectMany(Vec<Item>),
    /// One symbol was dragged
    Moved {
        symbol: SymbolId,
        to: Pt,
    },
    /// Anything else was dragged
    Shift {
        items: Vec<Item>,
        by: Pt,
    },
    WireDone(Vec<Pt>),
    Place {
        part: PartId,
        at: Pt,
        rot: Angle,
    },
    NoConnect(Pt),
    /// Two corners were clicked; `at` is the top left one
    Sheet {
        at: Pt,
        size: Pt,
    },
    /// A point on the edge of a child sheet's box
    Port {
        sheet: SheetId,
        at: Pt,
    },
    /// A child sheet's box was dragged
    SheetMoved {
        sheet: SheetId,
        to: Pt,
    },
    /// A child sheet's box was double-clicked
    Enter(SheetId),
    /// A line or rectangle was drawn
    Shape(DrawingKind),
    /// Where the text goes
    Text(Pt),
    /// Where the clipboard goes, top left
    Paste(Pt),
}
impl State {
    /// Takes back the unfinished drag, or the last point of the wire being drawn. `false`: nothing is unfinished.
    pub fn step_back(&mut self) -> bool {
        self.drag.take().is_some() || self.draft.pop().is_some()
    }
    /// Puts the point in the middle, large enough to read what is there.
    pub fn show_at(&mut self, at: Pt) {
        self.view.center = (at.x.0 as f64, at.y.0 as f64);
        self.view.scale = self.view.scale.max(8e-6);
        self.fitted = true;
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
}
/// A wheel zooms; two fingers on a trackpad move the sheet and a pinch zooms, as everywhere on a Mac. The middle
/// and the right button drag it.
pub fn navigate(view: &mut View, ui: &egui::Ui, resp: &egui::Response) {
    use egui::{Event as Input, MouseWheelSource as Source, Vec2};
    let id = resp.id.with("trackpad");
    let (events, zoom, smooth) = ui.input(|i| {
        let wheel = i.events.iter().filter_map(|e| match e {
            Input::MouseWheel { delta, source, .. } => {
                let pad = matches!(source, Source::Trackpad | Source::Momentum);
                Some((*delta, pad))
            }
            _ => None,
        });
        let wheel: Vec<_> = wheel.collect();
        (wheel, i.zoom_delta(), i.smooth_scroll_delta())
    });
    let mut pad = ui.data(|d| d.get_temp(id)).unwrap_or(false);
    if let Some((_, now)) = events.last() {
        // egui spreads a scroll over later frames, which carry no event.
        pad = *now;
        ui.data_mut(|d| d.insert_temp(id, pad));
    }
    let mut slide = |by: Vec2| {
        view.center.0 -= f64::from(by.x) / view.scale;
        view.center.1 -= f64::from(by.y) / view.scale;
    };
    // Besides the middle button, which many mice and every trackpad lack.
    if resp.dragged_by(PointerButton::Secondary) {
        slide(resp.drag_delta());
        ui.set_cursor_icon(CursorIcon::Grabbing);
    }
    if zoom != 1.0 || (smooth.x == 0.0 && !(pad && smooth.y != 0.0)) {
        return view.navigate(ui, resp);
    }
    if !resp.hovered() {
        return;
    }
    slide(if pad {
        events.iter().fold(Vec2::ZERO, |sum, e| sum + e.0)
    } else {
        // Shift and the wheel move sideways.
        Vec2::new(smooth.x, 0.0)
    });
}
/// Sheets with their depth, each parent before its children; sheets the root does not reach come last.
pub fn hierarchy(p: &Project) -> Vec<(SheetId, usize)> {
    let mut out: Vec<(SheetId, usize)> = Vec::new();
    let mut seen = BTreeSet::new();
    for start in std::iter::once(&p.root).chain(p.sheets.keys()) {
        let mut todo = vec![(*start, 0)];
        while let Some((id, depth)) = todo.pop() {
            let Some(sheet) = p.sheets.get(&id) else {
                continue;
            };
            if seen.insert(id) {
                out.push((id, depth));
                let children = sheet.children.iter().rev();
                todo.extend(children.map(|c| (c.sheet, depth + 1)));
            }
        }
    }
    out
}
/// The page number in the title block.
fn sheet_number(p: &Project, id: SheetId) -> usize {
    let all = hierarchy(p);
    all.iter().position(|x| x.0 == id).map_or(1, |n| n + 1)
}
/// What the first view shows: the drawing, or the empty page. Around a small drawing the page would leave the texts too
/// small to read.
fn extent(p: &Project, sh: &Sheet) -> (Pt, Pt) {
    let boxes = sh.symbols.values().map(|y| geom::symbol_box(p, y));
    let all = boxes
        .flat_map(|(a, b)| [a, b])
        .chain(sh.wires.values().flat_map(|w| w.path.iter().copied()))
        .chain(sh.children.iter().flat_map(|c| [c.at, c.at + c.size]))
        .chain(drawing_points(sh.shapes.values()));
    let far = Pt::new(20 * GRID, 20 * GRID);
    bounds(all)
        .or_else(|| paper_area(&sh.paper))
        .unwrap_or((Pt::default() - far, far))
}
/// Font size at which the space of a label is measured, large enough for rounding not to matter.
const MEASURED: f32 = 28.0;
/// The scene from the last frame if nothing changed since.
fn scene(ui: &egui::Ui, mut old: Option<Scene>, p: &Project, id: SheetId, sheet: &Sheet) -> Scene {
    if let Some(c) = old.take_if(|c| c.fresh(p, sheet)) {
        return c;
    }
    // Another sheet has other items, so nothing of the old one is found there.
    // Measured at one size, so the layout does not depend on the zoom; the extra room covers font rounding.
    let measure = |t: &str, mono: bool| {
        let font = if mono {
            FontId::monospace(MEASURED)
        } else {
            FontId::proportional(MEASURED)
        };
        let color = egui::Color32::PLACEHOLDER;
        let galley = ui.painter().layout_no_wrap(t.into(), font, color);
        galley.size() / MEASURED + egui::vec2(0.1, 0.0)
    };
    Scene::new(p, id, sheet, &measure, old.as_ref())
}
/// The corners of the box between two opposite ones.
fn corners(a: Pt, b: Pt) -> Vec<Pt> {
    vec![a, Pt { x: b.x, y: a.y }, b, Pt { x: a.x, y: b.y }]
}
fn line(kind: DrawingKind) -> Drawing {
    Drawing {
        layer: LayerId::default(),
        width: Nm(150_000),
        kind,
    }
}

pub fn show(ui: &mut egui::Ui, p: &Project, sheet: SheetId, s: &mut State) -> Vec<Event> {
    let mut out = Vec::new();
    let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    s.widget = Some(resp.id);
    let (tok, eda) = (Tokens::get(ui.ctx()), EdaTokens::get(ui.ctx()));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, tok.canvas);
    s.cursor = None;
    let Some(sh) = p.sheets.get(&sheet) else {
        return out;
    };
    // Until the user moves the view, it follows the size of the canvas.
    if s.fit
        .is_some_and(|(size, v)| size != rect.size() && v == s.view)
    {
        s.fitted = false;
    }
    if !s.fitted && rect.width() > 1.0 && rect.height() > 1.0 {
        let page = paper_area(&sh.paper).filter(|_| s.page);
        let (a, b) = page.unwrap_or_else(|| extent(p, sh));
        s.view.fit(rect, a, b);
        // Paper brings its own margin; a drawing keeps a little for the texts beside its parts.
        let paper = paper_area(&sh.paper) == Some((a, b));
        s.view.scale *= if paper { 1.3 } else { 1.15 };
        s.fitted = true;
        s.fit = Some((rect.size(), s.view));
    }
    if let Some(at) = s.reveal.take()
        && !rect.shrink(40.0).contains(s.view.to_screen(rect, at))
    {
        s.view.center = (at.x.0 as f64, at.y.0 as f64);
    }
    navigate(&mut s.view, ui, &resp);
    let c = scene(ui, s.scene.take(), p, sheet, sh);
    let tol = 6.0 / s.view.scale;
    let view = s.view;
    let world = |q: Pos2| view.to_world(rect, q);
    let hover = resp.hover_pos().map(world);
    s.cursor = hover;
    let click = resp
        .interact_pointer_pos()
        .filter(|_| resp.clicked())
        .map(world);
    let keys = ui.memory(|m| m.focused().is_none_or(|f| f == resp.id));
    let escape = keys && ui.input(|i| i.key_pressed(Key::Escape));
    let drawing = matches!(s.tool.as_str(), "wire" | "sheet" | "line" | "rectangle");
    if !drawing || escape {
        s.draft.clear();
    }

    let mut marks = Marks {
        differs: s.differs.clone(),
        ..Default::default()
    };
    let mut preview = Vec::new();
    let mut target = None;
    let mut mark = None;
    let mut band = None;
    let unit_hint;
    let mut hint = "";
    let selecting = !drawing
        && !matches!(
            s.tool.as_str(),
            "place" | "no_connect" | "port" | "text" | "paste"
        );
    if !selecting {
        s.drag = None;
        if resp.hovered() {
            ui.set_cursor_icon(CursorIcon::Crosshair);
        }
    }
    match s.tool.as_str() {
        "wire" => {
            marks.wiring = true;
            s.flip ^= keys && ui.input(|i| i.key_pressed(Key::Space));
            if let Some(at) = click {
                let at = snap_connect(p, sh, at, tol);
                let started = !s.draft.is_empty();
                if resp.double_clicked() {
                    if s.draft.len() >= 2 {
                        out.push(Event::WireDone(std::mem::take(&mut s.draft)));
                    }
                } else {
                    push_way(p, (sheet, sh), &mut s.draft, at, s.flip);
                    s.flip = false;
                    if started && s.draft.len() >= 2 && connects(p, sh, at) {
                        out.push(Event::WireDone(std::mem::take(&mut s.draft)));
                    }
                }
            }
            preview.clone_from(&s.draft);
            let end = hover.map(|h| snap_connect(p, sh, h, tol));
            target = end.filter(|q| connects(p, sh, *q));
            hint = match (preview.is_empty(), target.is_some()) {
                (true, true) => "Click to start",
                (true, false) => "Click a pin or a wire to start",
                (false, true) => "Click to connect",
                (false, false) => {
                    "Click for a corner, Space bends the other way, double-click ends"
                }
            };
            if let Some(q) = end.filter(|_| !preview.is_empty()) {
                push_way(p, (sheet, sh), &mut preview, q, s.flip);
            }
        }
        "place" => {
            hint = "Click to place, R turns, Esc ends";
            let own = || s.ghost.and_then(|g| p.parts.get(&g));
            if let Some(part) = s.ghost_part.as_ref().or_else(own)
                && s.ghost_unit > 0
            {
                let name = s.ghost_name.as_deref().unwrap_or(&part.name);
                let unit = part.unit_title(s.ghost_unit);
                unit_hint = format!("Click to place unit {unit} of {name}, R turns, Esc ends");
                hint = &unit_hint;
            }
            if let (Some(at), Some(part)) = (click, s.ghost) {
                out.push(Event::Place {
                    part,
                    at: snap(at),
                    rot: s.ghost_rot,
                });
            }
        }
        "paste" => {
            hint = "Click to paste, Esc cancels";
            out.extend(click.map(|q| Event::Paste(snap(q))));
        }
        "text" => {
            hint = "Click to place the text";
            out.extend(click.map(|q| Event::Text(snap(q))));
        }
        "no_connect" => {
            hint = "Click an open pin";
            marks.wiring = true;
            mark = hover.map(|h| snap_connect(p, sh, h, tol));
            out.extend(click.map(|q| Event::NoConnect(snap_connect(p, sh, q, tol))));
        }
        "sheet" | "rectangle" | "line" => {
            let boxed = s.tool != "line";
            if let Some(b) = click.map(snap) {
                match s.draft.first().copied() {
                    None => s.draft.push(b),
                    Some(a) if boxed && (a.x == b.x || a.y == b.y) => {}
                    Some(a) if a == b => {}
                    Some(a) => {
                        s.draft.clear();
                        if !boxed {
                            out.push(Event::Shape(DrawingKind::Seg(Seg::Line { a, b })));
                            // The next line starts where this one ended.
                            s.draft.push(b);
                        } else if s.tool == "rectangle" {
                            let (outer, holes) = (corners(a, b), Vec::new());
                            out.push(Event::Shape(DrawingKind::Poly(Poly { outer, holes })));
                        } else if let Some((at, b)) = bounds([a, b]) {
                            out.push(Event::Sheet { at, size: b - at });
                        }
                    }
                }
            }
            hint = match (boxed, s.draft.is_empty()) {
                (true, true) => "Click the first corner",
                (true, false) => "Click the opposite corner",
                (false, true) => "Click where the line starts",
                (false, false) => "Click where the line ends, Esc ends",
            };
            if let (Some(&a), Some(b)) = (s.draft.first(), hover.map(snap)) {
                preview = if boxed {
                    [corners(a, b), vec![a]].concat()
                } else {
                    vec![a, b]
                };
            }
        }
        "port" => {
            hint = "Click the edge of a child sheet";
            let port = |q: Pt| child_at(sh, q, tol).map(|c| (c.sheet, edge(c, q)));
            mark = hover.and_then(port).map(|q| q.1);
            if let Some((sheet, at)) = click.and_then(port) {
                out.push(Event::Port { sheet, at });
            }
        }
        _ => {
            let shift = ui.input(|i| i.modifiers.shift);
            let find = |q: Pt| hit(sh, &c, sheet, q, tol);
            if let Some(at) = click {
                let item = find(at);
                let child = match item {
                    Some(Item::Sheet(_, child)) if resp.double_clicked() => Some(child),
                    _ => None,
                };
                match item {
                    Some(item) if shift => {
                        let mut all = s.selected.clone();
                        match all.iter().position(|x| *x == item) {
                            Some(n) => drop(all.remove(n)),
                            None => all.push(item),
                        }
                        out.push(Event::SelectMany(all));
                    }
                    None if shift => {}
                    item => out.push(Event::Select(item)),
                }
                out.extend(child.map(Event::Enter));
            }
            if resp.secondary_clicked()
                && let Some(at) = resp.interact_pointer_pos().map(world)
            {
                let item = find(at);
                if item.as_ref().is_none_or(|x| !s.selected.contains(x)) {
                    out.push(Event::Select(item));
                }
            }
            if resp.drag_started_by(PointerButton::Primary)
                && let Some(from) = ui.input(|i| i.pointer.press_origin()).map(world)
            {
                let grab = find(from);
                s.drag = Some(match grab {
                    Some(item) => {
                        let at = anchor(sh, &item).unwrap_or(from);
                        let mut items = BTreeSet::new();
                        if s.selected.contains(&item) {
                            let own = |x: &&Item| anchor(sh, x).is_some();
                            items.extend(s.selected.iter().filter(own).cloned());
                        } else if shift {
                            items.extend(s.selected.iter().cloned());
                            items.insert(item);
                            let all = items.iter().cloned().collect();
                            out.push(Event::SelectMany(all));
                        } else {
                            items.insert(item.clone());
                            out.push(Event::Select(Some(item)));
                        }
                        Drag::Items { items, at, from }
                    }
                    None => Drag::Band { from, add: shift },
                });
            }
            if escape {
                s.drag = None;
            }
            let now = resp.interact_pointer_pos().map(world);
            let done = resp.drag_stopped_by(PointerButton::Primary);
            match (&s.drag, now) {
                (Some(Drag::Items { items, at, from }), Some(q)) => {
                    let by = snap(*at + (q - *from)) - *at;
                    marks.moving.clone_from(items);
                    marks.by = by;
                    if done && by != Pt::default() {
                        let only = items.iter().next().filter(|_| items.len() == 1);
                        out.push(match only {
                            Some(Item::Symbol(_, id)) => Event::Moved {
                                symbol: *id,
                                to: *at + by,
                            },
                            Some(Item::Sheet(_, id)) => Event::SheetMoved {
                                sheet: *id,
                                to: *at + by,
                            },
                            _ => Event::Shift {
                                items: items.iter().cloned().collect(),
                                by,
                            },
                        });
                    }
                    ui.set_cursor_icon(CursorIcon::Grabbing);
                }
                (Some(Drag::Band { from, add }), Some(q)) => {
                    if done {
                        let mut all = banded(sh, &c, sheet, *from, q);
                        if *add {
                            let old = s.selected.iter().filter(|x| !all.contains(x));
                            all = old.cloned().chain(all.clone()).collect();
                        }
                        out.push(Event::SelectMany(all));
                    } else {
                        band = Some((*from, q));
                    }
                }
                _ => {}
            }
            if !resp.dragged() {
                s.drag = None;
            }
            if s.drag.is_none() {
                marks.hover = hover.and_then(find);
            }
        }
    }

    let pen = Pen {
        painter: &painter,
        view,
        rect,
        eda,
        tok,
    };
    if !s.grid_off {
        pen.grid();
    }
    pen.frame(p, sheet, sh);
    marks.selected = s.selected.iter().cloned().collect();
    let after = (!marks.moving.is_empty()).then(|| moved(p, sh, &marks.moving, marks.by));
    pen.sheet(p, sheet, after.as_ref().unwrap_or(sh), &c, &marks);
    s.scene = Some(c);

    let active = Stroke::new(pen.wire_width(), eda.selection);
    if preview.len() >= 2 {
        pen.path(&preview, active);
    }
    if let Some(q) = target {
        pen.target(q);
    }
    if let Some(q) = mark {
        pen.cross(q, Stroke::new(1.75, eda.selection));
    }
    if let Some((a, b)) = band {
        pen.band(a, b);
    }
    let Some(pointer) = resp.hover_pos() else {
        return out;
    };
    let at = snap(world(pointer));
    let mut soft = painter.clone();
    soft.multiply_opacity(0.65);
    let mut ghost = Pen {
        painter: &soft,
        ..pen
    };
    match s.tool.as_str() {
        "place" => {
            let own = || s.ghost.and_then(|g| p.parts.get(&g));
            if let Some(part) = s.ghost_part.as_ref().or_else(own) {
                ghost.symbol(
                    &part.shown(s.ghost_unit),
                    (at, s.ghost_rot, false),
                    eda.symbol,
                );
            }
        }
        "text" if !s.name.trim().is_empty() => {
            let text = DrawingKind::Text {
                at,
                text: s.name.clone(),
                height: Nm(TEXT),
                rot: Angle(0),
            };
            ghost.shape(&line(text), tok.text);
        }
        "paste" => {
            if let Some(q) = &s.ghost_sheet
                && let Some(sheet) = q.sheets.get(&q.root)
            {
                let c = scene(ui, s.ghost_scene.take(), q, q.root, sheet);
                // The clip is drawn as if the origin were at the pointer.
                ghost.view.center.0 -= at.x.0 as f64;
                ghost.view.center.1 -= at.y.0 as f64;
                ghost.sheet(q, q.root, sheet, &c, &Marks::default());
                s.ghost_scene = Some(c);
            }
        }
        _ => {}
    }
    if !hint.is_empty() {
        let pen = Pen {
            painter: &painter,
            ..ghost
        };
        pen.hint(pointer, hint);
    }
    out
}
/// Height of new texts.
pub const TEXT: i64 = 2 * GRID;
