//! The right dock: properties of the selected thing, and the forms with steps.
use super::draft::{self, Array, Order, Sel};
use super::{Library, Panel, Tool, apply, attach, import, read_models};
use crate::parts_panel::{chooser, field, web};
use crate::pick::{Pick, browse};
use crate::state::AppState;
use cc_library::wizard::{self, Density, Family, Wizard};
use cc_look::Tokens;
use cc_model::*;
use cc_ui::dock;
use cc_ui::forms::{
    check_row, choice_row, figure_row, icon_push, info_row, number_row, push_button, segmented_row,
    text_row,
};
use cc_ui::shell::Tone;
use egui::{Key, TextEdit, Ui};

/// Lengths typed by the user stay within one metre, so arithmetic on them is safe.
const MAX: i64 = 1_000_000_000;
pub const KINDS: [(PinKind, &str); 8] = [
    (PinKind::Input, "Input"),
    (PinKind::Output, "Output"),
    (PinKind::Bidirectional, "Bidirectional"),
    (PinKind::Passive, "Passive"),
    (PinKind::PowerIn, "Power input"),
    (PinKind::PowerOut, "Power output"),
    (PinKind::OpenCollector, "Open collector"),
    (PinKind::NoConnect, "Not connected"),
];
pub const DIRECTIONS: [&str; 4] = ["Right", "Up", "Left", "Down"];
pub const SHAPES: [&str; 5] = ["Round", "Rectangle", "Oval", "Rounded rectangle", "Polygon"];
const ORDERS: [(Order, &str); 4] = [
    (Order::Rows, "Along rows"),
    (Order::Columns, "Down columns"),
    (Order::Around, "Around, like a DIP"),
    (Order::Balls, "A1, A2, B1"),
];
/// The layers a footprint drawing may be on.
const LAYERS: [(LayerId, &str); 4] = [
    (F_SILK, "Silkscreen"),
    (draft::F_COURTYARD, "Courtyard"),
    (draft::F_FAB, "Fabrication"),
    (F_CU, "Front copper"),
];

/// A length within `min..=MAX`; anything else is refused with a reason.
pub fn valid(v: f64, min: i64) -> Option<Nm> {
    Some(Nm::mm(v)).filter(|n| v.is_finite() && (min..=MAX).contains(&n.0))
}
fn length_row(ui: &mut Ui, label: &str, v: &mut Nm, min: i64, notice: &mut Option<String>) -> bool {
    let mut mm = Some(v.to_mm());
    if !number_row(ui, label, &mut mm, "mm") {
        return false;
    }
    match mm.and_then(|x| valid(x, min)) {
        Some(n) => *v = n,
        None => {
            let from = Nm(min).to_mm();
            *notice = Some(format!("{label} must be between {from} and 1000 mm."));
            return false;
        }
    }
    true
}
fn count_row(ui: &mut Ui, label: &str, v: &mut u32) {
    let mut n = Some(f64::from(*v));
    if number_row(ui, label, &mut n, "")
        && let Some(n) = n.filter(|n| (0.0..=100_000.0).contains(n))
    {
        *v = n.round() as u32;
    }
}
fn angle_row(ui: &mut Ui, v: &mut Angle, notice: &mut Option<String>) {
    let mut deg = Some(f64::from(v.0) / 1000.0);
    if number_row(ui, "Rotation", &mut deg, "°")
        && let Some(d) = deg
    {
        if d.abs() <= 3600.0 {
            *v = Angle(((d * 1000.0).round() as i32).rem_euclid(360_000));
        } else {
            *notice = Some("The rotation must be between -3600 and 3600 degrees.".into());
        }
    }
}
fn point_rows(ui: &mut Ui, labels: [&str; 2], p: &mut Pt, notice: &mut Option<String>) {
    length_row(ui, labels[0], &mut p.x, -MAX, notice);
    length_row(ui, labels[1], &mut p.y, -MAX, notice);
}
/// Changes a field under the name it already has; an empty value removes it.
fn field_row(ui: &mut Ui, label: &str, p: &mut Part) {
    let mut value = field(p, label).to_string();
    if !text_row(ui, label, &mut value) {
        return;
    }
    let known = p.fields.keys().find(|k| k.eq_ignore_ascii_case(label));
    let key = known.cloned().unwrap_or_else(|| label.to_lowercase());
    if value.is_empty() {
        p.fields.remove(&key);
    } else {
        p.fields.insert(key, value);
    }
}
/// Several lines of code. Applies when the field loses focus, `Cmd+Enter` included; Escape discards.
fn code(ui: &mut Ui, label: &str, value: &mut String) -> bool {
    let tk = Tokens::get(ui.ctx());
    let id = ui.make_persistent_id(("code", label));
    let mut draft = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| value.clone());
    let focus = ui.memory(|m| m.has_focus(id));
    if focus && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter)) {
        ui.memory_mut(|m| m.surrender_focus(id));
    }
    let edge = if focus { tk.accent } else { tk.field_border };
    let r = egui::Frame::NONE
        .fill(tk.control_fill)
        .stroke(egui::Stroke::new(1.0, edge))
        .corner_radius(Tokens::RADIUS)
        .show(ui, |ui| {
            let area = egui::ScrollArea::both().id_salt(id).max_height(220.0);
            let area = area.auto_shrink([false, true]);
            area.show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut draft)
                        .id(id)
                        .code_editor()
                        .lock_focus(false)
                        .desired_rows(6)
                        .desired_width(f32::INFINITY)
                        .frame(egui::Frame::NONE.inner_margin(8)),
                )
            })
            .inner
        })
        .inner;
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, draft));
        return false;
    }
    ui.data_mut(|d| d.remove_temp::<String>(id));
    if !r.lost_focus() || ui.input(|i| i.key_pressed(Key::Escape)) || *value == draft {
        return false;
    }
    *value = draft;
    true
}
fn part_rows(ui: &mut Ui, p: &mut Part) {
    text_row(ui, "Name", &mut p.name);
    text_row(ui, "Prefix", &mut p.prefix);
    field_row(ui, "Value", p);
    field_row(ui, "Description", p);
    field_row(ui, "Datasheet", p);
    let link = field(p, "datasheet");
    if web(link) {
        ui.hyperlink_to("Open datasheet", link).on_hover_text(link);
    }
    for (label, hide) in [
        ("Show pin names", &mut p.hide_names),
        ("Show pin numbers", &mut p.hide_numbers),
    ] {
        let mut on = !*hide;
        check_row(ui, label, &mut on);
        *hide = !on;
    }
}
/// "All units", "A", "B"…; only the first one for a part in one piece.
/// Fields with rows of their own, or that only our libraries write.
const KNOWN: [&str; 7] = [
    "value",
    "description",
    "datasheet",
    "footprint",
    "library",
    cc_library::own::VERSION,
    cc_library::own::NOTE,
];
fn other_fields(ui: &mut Ui, p: &mut Part, new: &mut String, notice: &mut Option<String>) {
    let known = |k: &str| KNOWN.iter().any(|x| x.eq_ignore_ascii_case(k));
    let mut remove = None;
    for (key, value) in p.fields.iter_mut().filter(|f| !known(f.0)) {
        let size = egui::vec2(ui.available_width(), Tokens::CONTROL);
        let side = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(size, side, |ui| {
            if ui
                .push_id(key, |ui| {
                    icon_push(ui, "delete", &format!("Remove the field {key}"))
                })
                .inner
            {
                remove = Some(key.clone());
            }
            text_row(ui, key, value);
        });
    }
    if let Some(key) = remove {
        p.fields.remove(&key);
    }
    let entered = text_row(ui, "New field", new) && ui.input(|i| i.key_pressed(Key::Enter));
    let name = new.trim().to_string();
    let clicked = ui
        .add_enabled_ui(!name.is_empty(), |ui| push_button(ui, "Add field", false))
        .inner;
    if name.is_empty() || !(entered || clicked) {
        return;
    }
    if known(&name) || p.fields.keys().any(|k| k.eq_ignore_ascii_case(&name)) {
        *notice = Some(format!("The part has a field {name} already."));
        return;
    }
    p.fields.insert(name, String::new());
    new.clear();
}
fn unit_names(part: &Part) -> Vec<String> {
    let all = (1..=part.unit_count()).map(|u| part.unit_title(u));
    std::iter::once("All units".to_string())
        .chain(all)
        .collect()
}
/// The unit on screen. Gives back the action a button asked for.
fn unit_rows(ui: &mut Ui, l: &mut Library) -> Option<&'static str> {
    let names = unit_names(&l.drafts.last()?.part);
    if names.len() == 1 {
        return push_button(ui, "Split into units", false).then_some("part.unit_add");
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut i = usize::from(l.unit);
    if choice_row(ui, "Show unit", &names, &mut i) {
        l.unit = u8::try_from(i).unwrap_or(l.unit);
        l.sel = None;
        l.symbol.fitted = false;
    }
    let mut out = None;
    ui.horizontal(|ui| {
        if push_button(ui, "Add unit", false) {
            out = Some("part.unit_add");
        }
        if l.unit > 0 && push_button(ui, "Remove unit", false) {
            out = Some("part.unit_remove");
        }
    });
    out
}
/// The footprint field; `true`: open the wizard.
fn footprint_rows(ui: &mut Ui, l: &mut Library, p: &mut Part, notice: &mut Option<String>) -> bool {
    let now = p.footprint.as_ref().map_or("", |f| &f.name).to_string();
    if let Some(id) = chooser(ui, &mut l.chooser, ("part", &p.prefix), &now, &l.fits) {
        l.footprint_file.ask(ui.ctx(), move || {
            let index = cc_library::shared().ok_or("The installed libraries are not ready yet.")?;
            index.footprint(&id)
        });
    }
    if l.footprint_file.busy() {
        ui.weak("Reading the footprint…");
    }
    let Some(f) = &mut p.footprint else {
        return push_button(ui, "Open the footprint wizard", false);
    };
    text_row(ui, "Name", &mut f.name);
    length_row(ui, "Height", &mut f.height, 0, notice);
    let mut path = f.models.first().map_or(String::new(), |m| m.path.clone());
    if text_row(ui, "3D model", &mut path) {
        let path = path.trim().to_string();
        if path.is_empty() {
            if !f.models.is_empty() {
                f.models.remove(0);
            }
        } else if let Some(m) = f.models.first_mut() {
            m.path = path;
        } else {
            f.models.push(Model3d {
                path,
                offset: [0.0; 3],
                scale: [1.0; 3],
                rotate: [0.0; 3],
            });
        }
    }
    info_row(ui, "Pads", &f.pads.len().to_string());
    false
}
/// `true`: attach a model from a file.
fn spice_rows(ui: &mut Ui, p: &mut Part, notice: &mut Option<String>) -> bool {
    let mut element = p.spice.as_ref().map_or(String::new(), |m| m.element.into());
    if text_row(ui, "Type", &mut element) {
        let mut letters = element.trim().chars();
        match (letters.next(), letters.next()) {
            (None, _) => p.spice = None,
            (Some(c), None) => match &mut p.spice {
                Some(m) => m.element = c,
                None => {
                    p.spice = Some(SpiceModel {
                        element: c,
                        nodes: p.pins.iter().map(|x| x.number.clone()).collect(),
                        card: None,
                    });
                }
            },
            _ => *notice = Some("The SPICE type is one letter, such as R, D, Q or X.".into()),
        }
    }
    if let Some(m) = &mut p.spice {
        let mut nodes = m.nodes.join(" ");
        if text_row(ui, "Nodes", &mut nodes) {
            m.nodes = nodes.split_whitespace().map(Into::into).collect();
        }
        let mut card = m.card.clone().unwrap_or_default();
        if code(ui, "Model", &mut card) {
            m.card = Some(card.trim_end().to_string()).filter(|c| !c.trim().is_empty());
        }
    }
    push_button(ui, "Attach model from file", false)
}
/// `units`: the choices when the part has units, the first is "All units".
fn pin_rows(ui: &mut Ui, p: &mut Pin, units: &[String], notice: &mut Option<String>) {
    text_row(ui, "Number", &mut p.number);
    text_row(ui, "Name", &mut p.name);
    if units.len() > 1 {
        let all: Vec<&str> = units.iter().map(String::as_str).collect();
        let mut i = usize::from(p.unit);
        if choice_row(ui, "Unit", &all, &mut i) {
            p.unit = u8::try_from(i).unwrap_or(p.unit);
        }
    }
    check_row(ui, "Hidden", &mut p.hidden);
    let mut i = kind_index(p.kind);
    if choice_row(ui, "Type", &KINDS.map(|k| k.1), &mut i)
        && let Some(k) = KINDS.get(i)
    {
        p.kind = k.0;
    }
    let mut i = direction(p.dir);
    if choice_row(ui, "Direction", &DIRECTIONS, &mut i) {
        p.dir = Angle(i as i32 * 90_000);
    }
    point_rows(ui, ["X", "Y"], &mut p.at, notice);
}
pub fn kind_index(kind: PinKind) -> usize {
    KINDS.iter().position(|k| k.0 == kind).unwrap_or(0)
}
/// An angle between the four directions has no index.
pub fn direction(a: Angle) -> usize {
    let turn = a.0.rem_euclid(360_000);
    if turn % 90_000 == 0 {
        (turn / 90_000) as usize
    } else {
        DIRECTIONS.len()
    }
}
pub fn shape_index(shape: &PadShape) -> usize {
    match shape {
        PadShape::Round => 0,
        PadShape::Rect => 1,
        PadShape::Oval => 2,
        PadShape::RoundRect { .. } => 3,
        PadShape::Polygon(_) => 4,
    }
}
/// The shapes to choose from; a polygon can be kept but not made here.
pub fn shapes(now: usize) -> &'static [&'static str] {
    SHAPES.get(..now.max(3) + 1).unwrap_or(&SHAPES)
}
pub fn set_shape(p: &mut Pad, i: usize) {
    p.shape = match i {
        0 => PadShape::Round,
        1 => PadShape::Rect,
        2 => PadShape::Oval,
        3 => PadShape::RoundRect {
            radius: Nm(p.size.x.min(p.size.y).0 / 4),
        },
        _ => return,
    };
}
fn pad_rows(ui: &mut Ui, p: &mut Pad, notice: &mut Option<String>) {
    text_row(ui, "Number", &mut p.number);
    let mut i = shape_index(&p.shape);
    if choice_row(ui, "Shape", shapes(i), &mut i) {
        set_shape(p, i);
    }
    if let PadShape::RoundRect { radius } = &mut p.shape {
        length_row(ui, "Radius", radius, 0, notice);
    }
    length_row(ui, "Width", &mut p.size.x, 1, notice);
    length_row(ui, "Height", &mut p.size.y, 1, notice);
    angle_row(ui, &mut p.rot, notice);
    point_rows(ui, ["X", "Y"], &mut p.at, notice);
    let old = p.drill.as_ref().map_or(Pt::default(), |d| d.size);
    let mut new = old;
    length_row(ui, "Drill", &mut new.x, 0, notice);
    if old.x == old.y {
        new.y = new.x;
    }
    if p.drill.is_some() {
        length_row(ui, "Drill height", &mut new.y, 0, notice);
    }
    if new != old {
        draft::set_drill(p, new);
    }
    if let Some(d) = &mut p.drill {
        check_row(ui, "Plated", &mut d.plated);
    } else {
        let mut back = usize::from(p.layers.contains(&B_CU) && !p.layers.contains(&F_CU));
        if segmented_row(ui, "Side", &["Front", "Back"], &mut back) {
            draft::set_back(p, back == 1);
        }
    }
    let m = &mut p.margin;
    length_row(ui, "Mask margin", &mut m.mask, -MAX, notice);
    length_row(ui, "Paste margin", &mut m.paste, -MAX, notice);
    let mut ratio = Some(m.paste_ratio * 100.0);
    if number_row(ui, "Paste ratio", &mut ratio, "%")
        && let Some(v) = ratio
    {
        if v.abs() <= 100.0 {
            m.paste_ratio = v / 100.0;
        } else {
            *notice = Some("The paste ratio must be between -100 and 100 %.".into());
        }
    }
    for (label, paste) in [("Solder mask opening", false), ("Solder paste", true)] {
        let mut on = draft::is_open(p, paste);
        if check_row(ui, label, &mut on) {
            draft::set_open(p, paste, on);
        }
    }
}
fn layer_row(ui: &mut Ui, layer: &mut LayerId) {
    let mut i = LAYERS
        .iter()
        .position(|x| x.0 == *layer)
        .unwrap_or(LAYERS.len());
    if choice_row(ui, "Layer", &LAYERS.map(|x| x.1), &mut i)
        && let Some(x) = LAYERS.get(i)
    {
        *layer = x.0;
    }
}
fn drawing_rows(ui: &mut Ui, d: &mut Drawing, footprint: bool, notice: &mut Option<String>) {
    if footprint {
        layer_row(ui, &mut d.layer);
    }
    match &mut d.kind {
        DrawingKind::Seg(Seg::Line { a, b }) => {
            point_rows(ui, ["Start X", "Start Y"], a, notice);
            point_rows(ui, ["End X", "End Y"], b, notice);
        }
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => {
            point_rows(ui, ["Start X", "Start Y"], a, notice);
            point_rows(ui, ["Middle X", "Middle Y"], mid, notice);
            point_rows(ui, ["End X", "End Y"], b, notice);
        }
        DrawingKind::Circle { c, r } => {
            point_rows(ui, ["Center X", "Center Y"], c, notice);
            length_row(ui, "Radius", r, 1, notice);
        }
        DrawingKind::Poly(q) => info_row(ui, "Corners", &q.outer.len().to_string()),
        DrawingKind::Text {
            at,
            text,
            height,
            rot,
        } => {
            text_row(ui, "Text", text);
            length_row(ui, "Height", height, 1, notice);
            angle_row(ui, rot, notice);
            point_rows(ui, ["X", "Y"], at, notice);
            return;
        }
    }
    length_row(ui, "Line width", &mut d.width, 0, notice);
}
/// Rows of one kind belong together; the margin is the dock's.
pub(super) fn group(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let pad = Tokens::PAD as i8;
    let margin = egui::Margin {
        left: pad,
        right: pad,
        top: 4,
        bottom: 10,
    };
    egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        body(ui);
    });
}
pub fn show(ui: &mut Ui, s: &mut AppState, p: &Project) {
    if let Some(f) = s.library.footprint_file.poll() {
        match f {
            Ok(f) => {
                let mut part = s.library.part();
                part.footprint = Some(f);
                s.library.edit(p, part);
                s.library.footprint.fitted = false;
            }
            Err(e) => s.fail(e),
        }
    }
    egui::ScrollArea::vertical()
        .id_salt("part_properties")
        .auto_shrink([false, false])
        .show(ui, |ui| match std::mem::take(&mut s.library.panel) {
            Panel::Properties => properties(ui, s, p),
            Panel::Import(path) => import_form(ui, s, path),
            Panel::Array(a) => array_form(ui, s, p, a),
            Panel::Wizard(w) => wizard_form(ui, s, p, w),
            Panel::Models(path, found) => models_form(ui, s, path, found),
            Panel::Own => super::own::show(ui, s),
        });
}
fn properties(ui: &mut Ui, s: &mut AppState, p: &Project) {
    let mut part = s.library.part();
    let sel = s.library.sel;
    let title = match sel {
        Some(Sel::Pin(_)) => "Pin",
        Some(Sel::Pad(_)) => "Pad",
        Some(Sel::Shape(_)) => "Symbol drawing",
        Some(Sel::Art(_)) => "Footprint drawing",
        None if s.library.tool != Tool::Select => "Drawing",
        None => "Part",
    };
    dock::title(ui, title, None);
    let d = s.library.drafts.last();
    let library = d.is_some_and(|d| d.builtin && !d.dirty());
    let mut add = false;
    if library && sel.is_none() {
        dock::note(
            ui,
            Tone::Plain,
            "Library part. A change starts a copy for this project.",
        );
        group(ui, |ui| add = push_button(ui, "Add to project", true));
    }
    let mut steps = (false, false);
    let (mut unit, mut refused) = (None, None);
    // The edit goes back into the unit it was read from.
    let shown = s.library.unit;
    // The text typed for one item must not appear in the fields of the next one.
    let id = d.map(|d| (d.id, d.base.name.clone()));
    ui.push_id((format!("{sel:?}"), id), |ui| {
        let notice = &mut refused;
        let l = &mut s.library;
        match sel {
            None if l.tool != Tool::Select => group(ui, |ui| {
                let mut layer = l.layer.unwrap_or(F_SILK);
                layer_row(ui, &mut layer);
                l.layer = Some(layer);
                ui.weak("The layer is for drawings in the footprint. Press Esc to stop drawing.");
            }),
            None => {
                group(ui, |ui| part_rows(ui, &mut part));
                dock::section(ui, "Other fields", |ui| {
                    other_fields(ui, &mut part, &mut l.new_field, notice);
                });
                dock::section(ui, "Units", |ui| unit = unit_rows(ui, l));
                dock::section(ui, "Footprint", |ui| {
                    steps.0 = footprint_rows(ui, l, &mut part, notice);
                });
                dock::section(ui, "Simulation model", |ui| {
                    steps.1 = spice_rows(ui, &mut part, notice);
                });
            }
            Some(Sel::Pin(i)) => {
                let units = unit_names(&part);
                if let Some(x) = part.pins.get_mut(i) {
                    group(ui, |ui| pin_rows(ui, x, &units, notice));
                }
            }
            Some(Sel::Pad(i)) => {
                let pads = part.footprint.as_mut().map(|f| &mut f.pads);
                if let Some(x) = pads.and_then(|v| v.get_mut(i)) {
                    group(ui, |ui| pad_rows(ui, x, notice));
                }
            }
            Some(Sel::Shape(i)) => {
                if let Some(x) = part.drawings.get_mut(i) {
                    group(ui, |ui| drawing_rows(ui, x, false, notice));
                }
            }
            Some(Sel::Art(i)) => {
                let all = part.footprint.as_mut().map(|f| &mut f.drawings);
                if let Some(x) = all.and_then(|v| v.get_mut(i)) {
                    group(ui, |ui| drawing_rows(ui, x, true, notice));
                }
            }
        }
    });
    let next = std::mem::replace(&mut s.library.unit, shown);
    s.library.edit(p, part);
    s.library.unit = next;
    if let Some(text) = refused {
        s.warn(text);
    }
    if let Some(id) = unit {
        apply(s, id);
    }
    if add {
        apply(s, "part.add");
    }
    if steps.0 {
        apply(s, "part.wizard");
    }
    if steps.1 {
        s.library.panel = Panel::Models(String::new(), Vec::new());
    }
}
/// The buttons under a form with steps. `Some(true)`: do it, `Some(false)`: close.
pub(super) fn finish(ui: &mut Ui, label: &str, ready: bool) -> Option<bool> {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let go = ui.add_enabled_ui(ready, |ui| push_button(ui, label, true));
        let go = go.inner;
        let close = push_button(ui, "Close", false);
        go.then_some(true).or(close.then_some(false))
    })
    .inner
}
fn import_form(ui: &mut Ui, s: &mut AppState, mut path: String) {
    dock::title(ui, "Import KiCad file", None);
    let mut done = None;
    group(ui, |ui| {
        ui.weak(
            "Reads the parts of a .kicad_sym file, or one .kicad_mod footprint, into this project.",
        );
        text_row(ui, "Path", &mut path);
        let kinds = Pick::File("KiCad libraries", &["kicad_sym", "kicad_mod"]);
        browse(ui, s, kinds, &mut path);
        done = finish(ui, "Import", true);
    });
    s.library.panel = match done {
        Some(false) => Panel::Properties,
        _ => Panel::Import(path.clone()),
    };
    if done == Some(true) {
        import(s, &path);
    }
}
fn models_form(ui: &mut Ui, s: &mut AppState, mut path: String, mut found: Vec<(String, String)>) {
    dock::title(ui, "Attach model from file", None);
    let (mut done, mut picked) = (None, None);
    group(ui, |ui| {
        ui.weak("The model is copied into the part, so the file is not needed later.");
        let old = path.clone();
        if text_row(ui, "Path", &mut path) && path != old {
            found.clear();
        }
        done = finish(ui, "Read models", true);
        if browse(ui, s, crate::pick::SPICE, &mut path) {
            found.clear();
            done = Some(true);
        }
    });
    if !found.is_empty() {
        dock::title(ui, "Models", Some(found.len()));
        let rows: Vec<_> = found
            .iter()
            .map(|(name, kind)| cc_ui::tree::Row {
                id: name.clone(),
                label: format!("{name}  {kind}"),
                icon: "simulate".into(),
                depth: 0,
                open: None,
                visible: None,
                selected: false,
            })
            .collect();
        if let Some(cc_ui::tree::Event::Select(name)) = cc_ui::tree::list(ui, &rows) {
            picked = Some(name);
        }
    }
    s.library.panel = match done {
        Some(false) => Panel::Properties,
        _ => Panel::Models(path.clone(), found),
    };
    if done == Some(true) {
        read_models(s, &path);
    }
    if let Some(name) = picked {
        attach(s, &path, &name);
    }
}
fn array_form(ui: &mut Ui, s: &mut AppState, p: &Project, mut a: Array) {
    let what = if a.pads { "pads" } else { "pins" };
    dock::title(ui, if a.pads { "Add pads" } else { "Add pins" }, None);
    let (mut done, mut refused) = (None, None);
    ui.push_id(a.pads, |ui| {
        group(ui, |ui| {
            let notice = &mut refused;
            count_row(ui, "Columns", &mut a.columns);
            count_row(ui, "Rows", &mut a.rows);
            length_row(ui, "Pitch X", &mut a.pitch.x, 1, notice);
            length_row(ui, "Pitch Y", &mut a.pitch.y, 1, notice);
            point_rows(ui, ["Center X", "Center Y"], &mut a.center, notice);
            let mut i = ORDERS.iter().position(|o| o.0 == a.order).unwrap_or(0);
            if choice_row(ui, "Numbering", &ORDERS.map(|o| o.1), &mut i)
                && let Some(o) = ORDERS.get(i)
            {
                a.order = o.0;
            }
            count_row(ui, "First number", &mut a.first);
            if !a.pads {
                ui.weak("Pins snap to the 1.27 mm grid.");
            }
            let n = a.columns.saturating_mul(a.rows);
            done = finish(ui, &format!("Add {n} {what}"), true);
        });
    });
    if let Some(text) = refused {
        s.warn(text);
    }
    s.library.panel = if done == Some(false) {
        Panel::Properties
    } else {
        Panel::Array(a.clone())
    };
    if done == Some(true) {
        let mut part = s.library.part();
        match a.add(&mut part, s.library.unit) {
            Ok(sel) => {
                s.library.edit(p, part);
                s.library.sel = Some(sel);
                s.library.panel = Panel::Properties;
                s.library.symbol.fitted = false;
                s.library.footprint.fitted = false;
            }
            Err(e) => s.fail(e),
        }
    }
}
fn span_row(ui: &mut Ui, label: &str, v: &mut wizard::Span, notice: &mut Option<String>) {
    let mut text = wizard::span_text(*v);
    if figure_row(ui, label, &mut text) {
        match wizard::parse_span(&text) {
            Some(x) => *v = x,
            None => {
                *notice = Some(format!(
                    "{label}: \"{text}\" is not a range. Type it as 5.8-6.2, 6±0.2 or 6."
                ));
            }
        }
    }
}
fn wizard_form(ui: &mut Ui, s: &mut AppState, p: &Project, mut w: Wizard) {
    dock::title(ui, "Footprint wizard", None);
    let old = w.clone();
    let (mut done, mut refused) = (None, None);
    let mut i = Family::ALL.iter().position(|f| *f == w.family).unwrap_or(0);
    group(ui, |ui| {
        if choice_row(ui, "Package", &Family::ALL.map(Family::label), &mut i)
            && let Some(f) = Family::ALL.get(i)
        {
            w = Wizard::new(*f);
        }
    });
    let f = w.family;
    ui.push_id(f.label(), |ui| {
        group(ui, |ui| {
            let notice = &mut refused;
            ui.weak("Dimensions from the datasheet in mm. A range is typed as 5.8-6.2.");
            let some = |ui: &mut Ui, counts: &[u32], pins: &mut u32| {
                let mut i = counts.iter().position(|n| n == pins).unwrap_or(0);
                let labels: Vec<String> = counts.iter().map(u32::to_string).collect();
                let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                if segmented_row(ui, "Pins", &labels, &mut i) {
                    *pins = counts.get(i).copied().unwrap_or(3);
                }
            };
            match f {
                Family::Sot => {
                    some(ui, &[3, 5, 6, 8], &mut w.pins);
                    if w.pins != old.pins {
                        w.pitch = Nm::mm(if w.pins == 8 { 0.65 } else { 0.95 });
                    }
                }
                Family::Sot223 => {
                    some(ui, &[3, 4], &mut w.pins);
                    ui.weak("With 3 pins the tab is pin 2, with 4 it is pin 4.");
                }
                Family::Bga => {
                    count_row(ui, "Columns", &mut w.columns);
                    count_row(ui, "Rows", &mut w.rows);
                    count_row(ui, "Empty columns", &mut w.omit.0);
                    count_row(ui, "Empty rows", &mut w.omit.1);
                }
                _ if f.two_ends() => {}
                _ => count_row(ui, "Pins", &mut w.pins),
            }
            if f.quad() {
                count_row(ui, "Pins on left", &mut w.side);
            }
            if f.grid() {
                count_row(ui, "Rows", &mut w.rows);
                let mut i = usize::from(w.down);
                if segmented_row(ui, "Count", &["Across", "Down"], &mut i) {
                    w.down = i == 1;
                }
            }
            if !f.two_ends() {
                length_row(ui, "Pitch", &mut w.pitch, 1, notice);
            }
            if f.grid() || f == Family::Bga {
                if w.row_pitch == old.pitch {
                    w.row_pitch = w.pitch;
                }
                length_row(ui, "Row pitch", &mut w.row_pitch, 1, notice);
            }
            if f != Family::Header {
                length_row(ui, "Body width", &mut w.width, 0, notice);
                length_row(ui, "Body length", &mut w.length, 0, notice);
            }
            length_row(ui, "Height", &mut w.height, 0, notice);
            if f == Family::Dip {
                length_row(ui, "Row spacing", &mut w.span.1, 1, notice);
                w.span.0 = w.span.1;
            }
            if f.leads() {
                span_row(ui, "Lead span", &mut w.span, notice);
                span_row(ui, "Lead length", &mut w.lead, notice);
            }
            let label = match f {
                Family::Bga => "Ball diameter",
                _ if f.drilled() => "Lead diameter",
                _ => "Lead width",
            };
            span_row(ui, label, &mut w.lead_width, notice);
            if f == Family::Sot223 {
                span_row(ui, "Tab width", &mut w.tab, notice);
            }
            if f.exposed() {
                length_row(ui, "Exposed pad X", &mut w.exposed.x, 0, notice);
                length_row(ui, "Exposed pad Y", &mut w.exposed.y, 0, notice);
            }
            let mut i = w.density as usize;
            if choice_row(ui, "Density", &Density::ALL.map(Density::label), &mut i)
                && let Some(d) = Density::ALL.get(i)
            {
                w.density = *d;
            }
        });
    });
    if f.quad() && w.pins != old.pins && w.family == old.family {
        w.side = w.pins / 4;
    }
    if let Some(text) = refused {
        s.warn(text);
    }
    let built = w.build();
    group(ui, |ui| {
        match &built {
            Ok(f) => {
                if let Some(pad) = f.pads.first() {
                    let size = format!("{} × {} mm", pad.size.x.to_mm(), pad.size.y.to_mm());
                    info_row(ui, "Pad size", &size);
                }
                if let Some([toe, heel, side]) = w.fillets() {
                    info_row(ui, "Toe, heel, side", &format!("{toe}, {heel}, {side} mm"));
                }
                info_row(ui, "Courtyard", &format!("{} mm around", w.excess()));
                ui.weak(
                    "Pad sizes are calculated as in IPC-7351. Compare them with the datasheet.",
                );
            }
            Err(e) => dock::note(ui, Tone::Error, e),
        }
        done = finish(ui, "Use this footprint", built.is_ok());
    });
    if w != old {
        s.library.footprint.fitted = false;
    }
    if let (Some(true), Ok(f)) = (done, &built) {
        let mut part = s.library.part();
        part.footprint = Some(f.clone());
        if part.pins.is_empty() && part.drawings.is_empty() {
            super::draft::box_symbol(&mut part);
            s.library.symbol.fitted = false;
        }
        s.library.edit(p, part);
        s.library.sel = None;
    }
    s.library.panel = match done {
        Some(_) => Panel::Properties,
        None => Panel::Wizard(w),
    };
    if done.is_some() {
        s.library.footprint.fitted = false;
    }
}
