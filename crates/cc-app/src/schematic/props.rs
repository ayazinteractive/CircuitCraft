//! Right dock: the properties of the selection, of the sheet, or what the active tool needs.
use super::project::{is_component, select_symbol};
use super::{Derived, Local, free_units, go_to, movable, number, place_rest, set_tool};
use crate::parts_panel::{Chooser, chooser, web};
use crate::state::AppState;
use cc_model::*;
use cc_ui::shell::Tone;
use cc_ui::tree::{self, Entry};
use cc_ui::{dock, forms};
use egui::{ScrollArea, Ui};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Paper as the command knows it, and as people call it.
const PAPERS: [(&str, &str); 8] = [
    ("", "No frame"),
    ("A4", "A4"),
    ("A3", "A3"),
    ("A2", "A2"),
    ("A1", "A1"),
    ("A0", "A0"),
    ("letter", "Letter"),
    ("ansi_b", "ANSI B"),
];
const INFO: [(&str, &str); 5] = [
    ("title", "Title"),
    ("company", "Company"),
    ("author", "Author"),
    ("revision", "Revision"),
    ("date", "Date"),
];
/// Pins listed for a net.
const PINS: usize = 100;

#[derive(Default)]
struct Models {
    path: String,
    found: Vec<Value>,
    /// A model whose pins do not match by name: its name, its pins, and the part's pin for each.
    pins: Option<(String, Vec<String>, Vec<usize>)>,
}
#[derive(Default)]
pub(super) struct Props {
    chooser: Chooser,
    /// Footprints that fit the selected part.
    fits: Option<(PartId, Vec<String>)>,
    /// Name and value of the field about to be added.
    field: (String, String),
    /// The SPICE file and the models in it, while one is being chosen.
    models: Option<Models>,
    /// Find, replace with, and in which field (0 is everywhere).
    replace: (String, String, usize),
    /// Renumber everything, not only what has no number; and row by row instead of column by column.
    annotate: (bool, bool),
    /// Edits of parts are for the channel on view only.
    only: bool,
    /// Name and members of the harness about to be added.
    harness: (String, String),
    /// What the entries above belong to.
    owner: Vec<Item>,
}

pub(super) fn show(ui: &mut Ui, s: &mut AppState, l: &mut Local, d: &Derived) {
    let mil = l.mil;
    let c = &mut l.props;
    if c.owner != s.schematic.selected {
        c.owner.clone_from(&s.schematic.selected);
        (c.field, c.models, c.chooser) = Default::default();
    }
    ScrollArea::vertical()
        .id_salt("properties")
        .auto_shrink([false, false])
        .show(ui, |ui| match s.schematic.tool.clone().as_str() {
            "annotate" => annotate(ui, s, c),
            "replace" => replace(ui, s, c),
            tool @ ("sheet" | "port" | "text" | "place" | "paste") => pending(ui, s, tool),
            _ => {
                // Another selection has other fields, so typed text never moves to the next item.
                let key = s.schematic.selected.first().cloned();
                let many = s.schematic.selected.len();
                ui.push_id((key, many), |ui| selection(ui, s, c, d, mil));
            }
        });
}
// --- Tools ---
fn pending(ui: &mut Ui, s: &mut AppState, tool: &str) {
    let (title, label, how) = match tool {
        "sheet" => ("New sheet", "Name", "Click two corners on the sheet."),
        "port" => ("New port", "Name", "Then click the edge of a child sheet."),
        "text" => ("New text", "Text", "Then click where it goes."),
        "paste" => (
            "Paste",
            "",
            "Click where the top left corner goes. Esc cancels.",
        ),
        _ => (
            "Place part",
            "",
            "Click to place it, as often as you like. R turns it, Esc ends.",
        ),
    };
    let how = match s.schematic.ghost_unit {
        1.. if tool == "place" => {
            "Click to place the units one after the other. R turns, Esc ends."
        }
        _ => how,
    };
    dock::title(ui, title, None);
    if let Some(part) = s.schematic.ghost_part.clone().filter(|_| tool == "place") {
        dock::rows(ui, |ui| {
            about_part(ui, &part);
            if s.schematic.ghost_unit > 0 {
                let name = s.schematic.ghost_name.as_deref().unwrap_or("New");
                let unit = part.unit_title(s.schematic.ghost_unit);
                forms::info_row(ui, "Unit", &format!("{unit} of {name}"));
            }
        });
    }
    if !label.is_empty() {
        dock::rows(ui, |ui| {
            // The next port needs a name too, so every new one gives the field the keyboard again.
            let made = (tool.to_string(), s.session.revision());
            let id = ui.scope_id().with("pending");
            let take = ui.data(|d| d.get_temp(id)).as_ref() != Some(&made);
            ui.data_mut(|d| d.insert_temp(id, made));
            // The canvas needs the text on every keystroke, for the picture at the pointer.
            forms::live_field(ui, label, &mut s.schematic.name, take);
            if tool == "sheet" {
                again(ui, s);
            }
        });
    }
    dock::empty(ui, how, None);
    dock::rows(ui, |ui| {
        if forms::push_button(ui, "Cancel", false) {
            set_tool(s, "select");
        }
    });
}
/// A new sheet is empty, or one that is there used once more.
fn again(ui: &mut Ui, s: &mut AppState) {
    let p = s.session.project().clone();
    let own = p.sheets.iter();
    let own = own.filter(|(id, x)| **id != p.root && x.same_as.is_none());
    let own: Vec<(SheetId, &str)> = own.map(|(id, x)| (*id, x.name.as_str())).collect();
    if own.is_empty() {
        return;
    }
    let mut names = vec!["Nothing yet"];
    names.extend(own.iter().map(|x| x.1));
    let old = own.iter().position(|x| Some(x.0) == s.schematic.same_as);
    let mut now = old.map_or(0, |i| i + 1);
    if forms::choice_row(ui, "Shows", &names, &mut now) {
        s.schematic.same_as = now.checked_sub(1).and_then(|i| own.get(i)).map(|x| x.0);
    }
}
fn annotate(ui: &mut Ui, s: &mut AppState, c: &mut Props) {
    dock::title(ui, "Annotate", None);
    let (all, across) = &mut c.annotate;
    let (mut scope, mut order) = (usize::from(*all), usize::from(*across));
    let mut act = None;
    dock::rows(ui, |ui| {
        if forms::segmented_row(ui, "Number", &["Missing", "All"], &mut scope) {
            *all = scope == 1;
        }
        if forms::segmented_row(ui, "Order", &["Down", "Across"], &mut order) {
            *across = order == 1;
        }
    });
    if *all {
        let text =
            "Every designator with a number changes. The board follows with the next Update PCB.";
        dock::note(ui, Tone::Warning, text);
    }
    dock::rows(ui, |ui| {
        ui.horizontal(|ui| {
            for (text, main) in [("Annotate", true), ("Cancel", false)] {
                if forms::push_button(ui, text, main) {
                    act = Some(main);
                }
            }
        });
    });
    if act == Some(true) {
        let q = json!({
            "scope": if *all { "all" } else { "missing" },
            "order": if *across { "across" } else { "down" },
        });
        let Some(v) = s.run("schematic.annotate", q) else {
            return;
        };
        let n = v["changes"].as_array().map_or(0, Vec::len);
        s.notice = Some(match n {
            0 => "Every designator already has its number.".into(),
            1 => "1 designator changed.".into(),
            n => format!("{n} designators changed."),
        });
    }
    if act.is_some() {
        set_tool(s, "select");
    }
}
fn replace(ui: &mut Ui, s: &mut AppState, c: &mut Props) {
    dock::title(ui, "Find and replace", None);
    let (find, with, place) = &mut c.replace;
    let mut act = None;
    dock::rows(ui, |ui| {
        forms::text_row(ui, "Find", find);
        // Enter in the last field does what the button does.
        if forms::text_row(ui, "Replace with", with)
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
        {
            act = Some(true);
        }
        forms::choice_row(
            ui,
            "In",
            &["Fields and net names", "Values", "Net names"],
            place,
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for (text, main) in [("Replace all", true), ("Close", false)] {
                if forms::push_button(ui, text, main) {
                    act = Some(main);
                }
            }
        });
    });
    match act {
        Some(true) => {
            let mut q = json!({"find": find, "with": with});
            if let Some(key) = [None, Some("value"), Some("net_name")]
                .get(*place)
                .copied()
                .flatten()
            {
                q["key"] = key.into();
            }
            if let Some(v) = s.run("schematic.replace", q) {
                s.notice = Some(match v["count"].as_u64().unwrap_or(0) {
                    0 => "Nothing was found.".into(),
                    1 => "Replaced in 1 place.".into(),
                    n => format!("Replaced in {n} places."),
                });
            }
        }
        Some(false) => set_tool(s, "select"),
        None => {}
    }
}

// --- Selection ---
fn selection(ui: &mut Ui, s: &mut AppState, c: &mut Props, d: &Derived, mil: bool) {
    let p = &d.project;
    let items = movable(&s.schematic.selected);
    let own = d.uses.iter().filter(|u| u.drawing == s.schematic.sheet);
    let own = own.count();
    if own > 1 && !items.is_empty() {
        let name = p.sheets.get(&s.schematic.sheet).map_or("", |x| &x.name);
        let text =
            format!("{name} is used {own} times. What you change here changes in every channel.");
        let here = super::channel(&d.uses, s.schematic.sheet, s.schematic.channel);
        let parts = |i: &Item| match i {
            Item::Symbol(_, id) => {
                let y = p
                    .sheets
                    .get(&s.schematic.sheet)
                    .and_then(|x| x.symbols.get(id));
                y.is_some_and(|y| is_component(p, y))
            }
            _ => false,
        };
        if let (Some(u), true) = (here, items.iter().all(parts)) {
            let (all, one) = ("All", format!("Only {}", u.name));
            let mut now = usize::from(c.only);
            dock::rows(ui, |ui| {
                forms::segmented_row(ui, "Edits change", &[all, &one], &mut now);
            });
            c.only = now == 1;
            if c.only {
                return in_one(ui, s, d, u, &items);
            }
        }
        dock::note(ui, Tone::Plain, &text);
    }
    let of = |i: &Item| match i {
        Item::Symbol(sheet, id) => Some((*id, p.sheets.get(sheet)?.symbols.get(id)?)),
        _ => None,
    };
    let parts: Vec<(SymbolId, &Symbol)> = items.iter().filter_map(of).collect();
    if let Some(net) = net_of(s, d, &items) {
        return wire(ui, s, d, net, &items);
    }
    match &items[..] {
        [] => document(ui, s, c, d),
        [Item::Sheet(sheet, id)] => child(ui, s, d, *sheet, *id),
        [Item::Shape(sheet, id)] => shape(ui, s, p, *sheet, *id),
        _ => {
            if parts.len() != items.len() {
                several(ui, &items);
            }
            if !parts.is_empty() {
                components(ui, s, c, p, &parts, mil);
            }
        }
    }
}
/// The selected parts as one channel has them; edits stay in that channel.
fn in_one(ui: &mut Ui, s: &mut AppState, d: &Derived, u: &Use, items: &[Item]) {
    let on = d.flat.sheets.get(&u.id);
    let all: Vec<(SymbolId, &Symbol)> = (super::symbols(items).iter())
        .filter_map(|k| Some((u.symbol(*k), on?.symbols.get(&u.symbol(*k))?)))
        .collect();
    let ids: Vec<SymbolId> = all.iter().map(|x| x.0).collect();
    match all[..] {
        [(_, y)] => dock::title(ui, &y.label(), None),
        _ => dock::title(ui, "Components", Some(all.len())),
    }
    let mut set: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut fitted_now = None;
    ui.push_id(u.id.0, |ui| {
        dock::rows(ui, |ui| {
            let keys: BTreeSet<&str> = (all.iter())
                .flat_map(|x| x.1.fields.keys().map(String::as_str))
                .chain(["value"])
                .filter(|k| !k.starts_with("ki_"))
                .filter(|k| !["dnp", "footprint", "library", "description"].contains(k))
                .collect();
            let first = |k: &&str| *k != "value";
            let mut keys: Vec<&str> = keys.into_iter().collect();
            keys.sort_by_key(first);
            for k in keys {
                let mut now = shared(
                    all.iter()
                        .map(|x| x.1.fields.get(k).cloned().unwrap_or_default()),
                );
                let label = if k == "value" { "Value" } else { k };
                if forms::mixed_row(ui, label, &mut now) {
                    set.insert(k.into(), Some(now.unwrap_or_default()));
                }
            }
            let mut on = shared(all.iter().map(|x| fitted(x.1))).unwrap_or(false);
            if forms::check_row(ui, "Fitted", &mut on) {
                fitted_now = Some(on);
            }
        });
    });
    let own = |id: &SymbolId| d.project.channels.get(id);
    let differ: BTreeSet<&str> = ids
        .iter()
        .filter_map(own)
        .flatten()
        .map(|x| match x.0.as_str() {
            "dnp" => "fitted",
            k => k,
        })
        .collect();
    if differ.is_empty() {
        dock::note(
            ui,
            Tone::Plain,
            "Nothing differs from the drawing in this channel yet.",
        );
    } else {
        let differ: Vec<&str> = differ.into_iter().collect();
        let text = format!("Different in {}: {}.", u.name, differ.join(", "));
        dock::note(ui, Tone::Plain, &text);
        let back = dock_button(ui, "Use the values of the drawing");
        if back {
            let base: BTreeMap<&String, Option<String>> = (ids.iter().filter_map(own).flatten())
                .filter(|x| x.0 != "dnp")
                .map(|x| (x.0, None))
                .collect();
            let drawn = d.project.sheets.get(&u.drawing);
            let mut cmds = Vec::new();
            for (k, id) in super::symbols(items).iter().zip(&ids) {
                let on = drawn.and_then(|x| x.symbols.get(k)).is_none_or(fitted);
                let q = json!({"symbols": [id], "fields": base, "fitted": on});
                cmds.push(("channel.assign".to_string(), q));
            }
            s.batch(&cmds);
        }
    }
    if !set.is_empty() || fitted_now.is_some() {
        let q = json!({"symbols": ids, "fields": set, "fitted": fitted_now});
        s.run("channel.assign", q);
    }
}
fn dock_button(ui: &mut Ui, text: &str) -> bool {
    let mut hit = false;
    dock::rows(ui, |ui| hit = forms::push_button(ui, text, false));
    hit
}
/// The net if the selection is one wire, or a net with its wires.
fn net_of<'a>(s: &AppState, d: &'a Derived, items: &[Item]) -> Option<&'a cc_net::Net> {
    let named = s.schematic.selected.iter().find_map(|i| match i {
        Item::Net(n) => Some(n),
        _ => None,
    });
    if let Some(name) = named {
        return d.nets.iter().find(|n| n.name == *name);
    }
    let wire = |i: &Item| match i {
        Item::Wire(sheet, id) => Some((*sheet, *id)),
        _ => None,
    };
    let first = items.first().and_then(wire)?;
    let net = d.nets.iter().find(|n| n.wires.contains(&first))?;
    let own = |i: &Item| wire(i).is_some_and(|w| net.wires.contains(&w));
    items.iter().all(own).then_some(net)
}
fn several(ui: &mut Ui, items: &[Item]) {
    dock::title(ui, "Selection", Some(items.len()));
    let count = |f: fn(&Item) -> bool| items.iter().filter(|i| f(i)).count();
    let rows = [
        ("Components", count(|i| matches!(i, Item::Symbol(..)))),
        ("Wires", count(|i| matches!(i, Item::Wire(..)))),
        ("Sheets", count(|i| matches!(i, Item::Sheet(..)))),
        ("Texts and shapes", count(|i| matches!(i, Item::Shape(..)))),
    ];
    dock::rows(ui, |ui| {
        for (what, n) in rows.into_iter().filter(|x| x.1 > 0) {
            forms::info_row(ui, what, &n.to_string());
        }
    });
}
/// The value all have in common; `None` if they differ.
fn shared<T: PartialEq>(mut all: impl Iterator<Item = T>) -> Option<T> {
    let first = all.next()?;
    all.all(|x| x == first).then_some(first)
}
pub(super) fn fitted(y: &Symbol) -> bool {
    let no = |v: &String| v.trim().eq_ignore_ascii_case("yes");
    !y.fields.get("dnp").is_some_and(no)
}
pub(super) fn set_fitted(s: &mut AppState, ids: &[SymbolId], fit: bool) {
    let dnp = if fit { "" } else { "yes" };
    s.run(
        "schematic.set_fields",
        json!({"ids": ids, "fields": {"dnp": dnp}}),
    );
}
fn about_part(ui: &mut Ui, part: &Part) {
    forms::info_row(ui, "Part", &part.name);
    if let Some(id) = part.fields.get("library").filter(|x| **x != part.name) {
        forms::info_row(ui, "Library", id);
    }
    let about = part
        .fields
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("description"));
    if let Some((_, text)) = about.filter(|x| !x.1.is_empty()) {
        forms::info_row(ui, "Description", text);
    }
    if let Some(units) = part.units_text() {
        forms::info_row(ui, "Drawn as", &units);
    }
}
/// Power symbols have a net and nothing else.
fn power(ui: &mut Ui, p: &Project, all: &[(SymbolId, &Symbol)]) {
    let count = if all.len() > 1 { Some(all.len()) } else { None };
    dock::title(ui, "Power port", count);
    let net = |y: &Symbol| p.parts.get(&y.part).map_or("", |x| &x.name);
    let net = shared(all.iter().map(|x| net(x.1))).unwrap_or("Mixed");
    dock::rows(ui, |ui| forms::info_row(ui, "Net", net));
    dock::empty(
        ui,
        "Every power port with this name is the same net, on all sheets.",
        None,
    );
}
fn components(
    ui: &mut Ui,
    s: &mut AppState,
    c: &mut Props,
    p: &Project,
    all: &[(SymbolId, &Symbol)],
    mil: bool,
) {
    if !all.iter().any(|x| is_component(p, x.1)) {
        return power(ui, p, all);
    }
    let ids: Vec<SymbolId> = all.iter().map(|x| x.0).collect();
    let mut set: BTreeMap<String, String> = BTreeMap::new();
    let one = if let [(_, y)] = all { Some(*y) } else { None };
    match one {
        Some(y) => dock::title(ui, &y.label(), None),
        None => dock::title(ui, "Components", Some(all.len())),
    }
    if let Some(v) = p.active_variant.and_then(|id| p.variants.get(&id)) {
        let text = format!(
            "The sheet shows the variant {}. The values here are those of the base design; change the variant in the parts table.",
            v.name
        );
        dock::note(ui, Tone::Plain, &text);
    }
    let part = shared(all.iter().map(|x| x.1.part)).and_then(|id| Some((id, p.parts.get(&id)?)));
    dock::rows(ui, |ui| {
        if let Some(y) = one {
            let mut name = y.designator.clone();
            if forms::text_row(ui, "Designator", &mut name) && name != y.designator {
                set.insert("designator".into(), name);
            }
        }
        let value = |y: &Symbol| y.fields.get("value").cloned().unwrap_or_default();
        let mut now = shared(all.iter().map(|x| value(x.1)));
        if forms::mixed_row(ui, "Value", &mut now) {
            set.insert("value".into(), now.unwrap_or_default());
        }
        match part {
            Some((_, part)) => about_part(ui, part),
            None => forms::info_row(ui, "Part", "Mixed"),
        }
        if let (Some(y), Some((id, part))) = (one, part) {
            unit_rows(ui, s, p, (ids[0], y), (id, part));
        }
        let fit = shared(all.iter().map(|x| fitted(x.1)));
        let mut on = fit.unwrap_or(false);
        let label = if fit.is_some() {
            "Fitted"
        } else {
            "Fitted (mixed)"
        };
        if forms::check_row(ui, label, &mut on) {
            set.insert("dnp".into(), if on { "" } else { "yes" }.into());
        }
        if let Some(y) = one {
            let (x, z) = (number(y.at.x, mil), number(y.at.y, mil));
            let unit = if mil { "mil" } else { "mm" };
            forms::info_row(ui, "Position", &format!("{x}, {z} {unit}"));
        }
    });
    dock::section(ui, "Footprint", |ui| footprint(ui, s, c, p, all, &ids));
    let sheet_key = |k: &str| k.eq_ignore_ascii_case("datasheet");
    dock::section(ui, "Datasheet", |ui| {
        let sheet = |y: &Symbol| {
            y.fields
                .iter()
                .find(|x| sheet_key(x.0))
                .map(|x| x.1.clone())
        };
        let key = all
            .iter()
            .find_map(|x| x.1.fields.keys().find(|k| sheet_key(k)));
        let mut now = shared(all.iter().map(|x| sheet(x.1).unwrap_or_default()));
        if forms::mixed_row(ui, "Link", &mut now) {
            let key = key.cloned().unwrap_or_else(|| "datasheet".into());
            set.insert(key, now.clone().unwrap_or_default().trim().into());
        }
        let link = now.filter(|x| web(x));
        if let Some(link) = link
            && forms::push_button(ui, "Copy link", false)
        {
            ui.ctx().copy_text(link);
            s.notice = Some("Link copied.".into());
        }
    });
    dock::section(ui, "Fields", |ui| fields(ui, c, all, &mut set));
    if let (Some(_), Some((_, part))) = (one, part) {
        dock::section(ui, "Simulation", |ui| simulation(ui, s, c, ids[0], part));
    }
    if !set.is_empty() {
        s.run("schematic.set_fields", json!({"ids": ids, "fields": set}));
    }
}
/// Which unit the symbol shows, and a button for those that are not on any sheet.
fn unit_rows(
    ui: &mut Ui,
    s: &mut AppState,
    p: &Project,
    (symbol, y): (SymbolId, &Symbol),
    (id, part): (PartId, &Part),
) {
    if part.units.is_empty() {
        return;
    }
    let free = if y.unit > 0 {
        free_units(p, id, &y.designator)
    } else {
        (1..=part.unit_count()).collect()
    };
    let mut all = free.clone();
    if y.unit == 0 || free.len() + 1 == part.units.len() {
        all.push(0);
    }
    if y.unit > 0 {
        all.push(y.unit);
    }
    all.sort_unstable();
    let title = |u: &u8| match u {
        0 => "Whole part".into(),
        u => part.unit_title(*u),
    };
    let titles: Vec<String> = all.iter().map(title).collect();
    let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
    let mut now = all.iter().position(|u| *u == y.unit).unwrap_or(0);
    if forms::choice_row(ui, "Unit", &titles, &mut now)
        && let Some(unit) = all.get(now)
    {
        let reply = s.run("schematic.set_unit", json!({"id": symbol, "unit": unit}));
        super::report_cut(s, reply.as_slice());
    }
    if y.unit > 0 && !free.is_empty() && forms::push_button(ui, "Place the other units", false) {
        place_rest(s, id, &y.designator);
    }
}
fn footprint(
    ui: &mut Ui,
    s: &mut AppState,
    c: &mut Props,
    p: &Project,
    all: &[(SymbolId, &Symbol)],
    ids: &[SymbolId],
) {
    let of = |y: &Symbol| {
        // The full id, if the footprint came from a library.
        if let Some(id) = y.fields.get("footprint").filter(|f| !f.is_empty()) {
            return id.clone();
        }
        let part = p.parts.get(&y.part);
        let own = part.and_then(|x| x.footprint.as_ref());
        own.map(|f| f.name.clone()).unwrap_or_default()
    };
    let now = shared(all.iter().map(|x| of(x.1)));
    let Some(first) = all.first().map(|x| x.1.part) else {
        return;
    };
    // The command reads the installed libraries if nobody did yet, which takes seconds.
    let part = p.parts.get(&first);
    let own = part.and_then(|x| x.fields.get("library"));
    let ready = cc_library::opened().is_some() || own.is_some_and(|l| cc_library::is_own(l));
    if ready && c.fits.as_ref().is_none_or(|x| x.0 != first) {
        let q = json!({"part": first, "limit": 200});
        let found = s.run("library.footprints", q);
        let found = found.and_then(|mut v| serde_json::from_value(v["footprints"].take()).ok());
        c.fits = Some((first, found.unwrap_or_default()));
    }
    let prefix = p.parts.get(&first).map_or("", |x| &x.prefix).to_owned();
    let fits = c.fits.as_ref().map_or(&[][..], |x| &x.1);
    let shown = now.as_deref().unwrap_or("Mixed");
    if let Some(id) = chooser(
        ui,
        &mut c.chooser,
        (&String::from(first), &prefix),
        shown,
        fits,
    ) {
        s.run(
            "schematic.set_footprint",
            json!({"ids": ids, "footprint": id}),
        );
        c.fits = None;
    }
    if !shown.is_empty() && forms::push_button(ui, "Remove footprint", false) {
        s.run(
            "schematic.set_footprint",
            json!({"ids": ids, "footprint": ""}),
        );
    }
}
/// Every other field, and a row to add one.
fn fields(
    ui: &mut Ui,
    c: &mut Props,
    all: &[(SymbolId, &Symbol)],
    set: &mut BTreeMap<String, String>,
) {
    let shown = |k: &&String| {
        let own = [
            "value",
            "dnp",
            "datasheet",
            "description",
            "footprint",
            "library",
        ];
        !k.starts_with("ki_") && !own.iter().any(|x| k.eq_ignore_ascii_case(x))
    };
    let keys: BTreeSet<&String> = all
        .iter()
        .flat_map(|x| x.1.fields.keys())
        .filter(shown)
        .collect();
    for key in keys {
        let mut now = shared(
            all.iter()
                .map(|x| x.1.fields.get(key).cloned().unwrap_or_default()),
        );
        if forms::mixed_row(ui, key, &mut now) {
            set.insert(key.clone(), now.unwrap_or_default());
        }
    }
    ui.push_id("new field", |ui| {
        let (key, value) = &mut c.field;
        forms::text_row(ui, "Field name", key);
        let entered = forms::text_row(ui, "Field value", value)
            && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let ready = !key.trim().is_empty() && !value.trim().is_empty();
        let add = ui.add_enabled_ui(ready, |ui| forms::push_button(ui, "Add field", false));
        if ready && (add.inner || entered) {
            set.insert(key.trim().into(), value.trim().into());
            c.field = Default::default();
        }
    });
}
fn simulation(ui: &mut Ui, s: &mut AppState, c: &mut Props, id: SymbolId, part: &Part) {
    match &part.spice {
        None => {
            dock::empty(
                ui,
                "No SPICE model: this part is left out of the simulation.",
                None,
            );
        }
        Some(m) => {
            let kind = match m.element {
                'R' => "Resistor",
                'C' => "Capacitor",
                'L' => "Inductor",
                'D' => "Diode",
                'Q' => "Bipolar transistor",
                'M' => "MOSFET",
                'J' => "JFET",
                'V' => "Voltage source",
                'I' => "Current source",
                'X' => "Subcircuit",
                _ => "Other",
            };
            forms::info_row(ui, "Kind", kind);
            let card = m.card.as_deref().unwrap_or_default();
            // ".model NAME …" or ".subckt NAME …"
            if let Some(name) = card.split_whitespace().nth(1) {
                forms::info_row(ui, "Model", name);
            }
        }
    }
    let Some(m) = &mut c.models else {
        if forms::push_button(ui, "Attach a model…", false) {
            c.models = Some(Models::default());
        }
        return;
    };
    let done = match &mut m.pins {
        Some(_) => assign(ui, s, m, id, part),
        None => choose(ui, s, m, id),
    };
    if done || forms::push_button(ui, "Cancel", false) {
        c.models = None;
    }
}
/// The file and the models in it. `true` once one is attached.
fn choose(ui: &mut Ui, s: &mut AppState, m: &mut Models, id: SymbolId) -> bool {
    let typed = forms::text_row(ui, "SPICE file", &mut m.path);
    let chosen = crate::pick::browse(ui, s, crate::pick::SPICE, &mut m.path);
    if (typed || chosen) && !m.path.trim().is_empty() {
        let v = s.run("library.spice_models", json!({"path": m.path.trim()}));
        let empty = v.as_ref().is_some_and(|v| v["models"] == json!([]));
        m.found = v
            .and_then(|v| v["models"].as_array().cloned())
            .unwrap_or_default();
        if empty {
            s.notice = Some("This file holds no .model and no .subckt.".into());
        }
    }
    if m.found.is_empty() {
        dock::empty(
            ui,
            "Choose a .lib, .mod or .cir file, or type its path and press Enter.",
            None,
        );
    }
    let mut chosen = None;
    for x in m.found.iter().take(PINS) {
        let entry = Entry {
            icon: "simulate",
            title: x["name"].as_str().unwrap_or_default(),
            detail: x["kind"].as_str().unwrap_or_default(),
            ..Default::default()
        };
        if tree::entry(ui, &entry).clicked() {
            chosen = Some((entry.title.to_string(), x["pins"].clone()));
        }
    }
    let Some((name, pins)) = chosen else {
        return false;
    };
    let q = json!({"id": id, "path": m.path.trim(), "name": name});
    if s.run("schematic.set_model", q).is_some() {
        return true;
    }
    // Most often the pin names differ, so the user says which is which.
    let pins: Vec<String> = serde_json::from_value(pins).unwrap_or_default();
    if !pins.is_empty() {
        let first = (0..pins.len()).collect();
        m.pins = Some((name, pins, first));
    }
    false
}
/// Which pin of the part each pin of the model is. `true` once the model is attached.
fn assign(ui: &mut Ui, s: &mut AppState, m: &mut Models, id: SymbolId, part: &Part) -> bool {
    let Some((name, pins, to)) = &mut m.pins else {
        return false;
    };
    let label = |n: &Pin| {
        if n.name == n.number || n.name == "~" {
            n.number.clone()
        } else {
            format!("{} {}", n.number, n.name)
        }
    };
    let own: Vec<String> = part.pins.iter().map(label).collect();
    let own: Vec<&str> = own.iter().map(String::as_str).collect();
    dock::empty(
        ui,
        &format!("Which pin of the part is each pin of {name}?"),
        None,
    );
    for (pin, to) in pins.iter().zip(to.iter_mut()) {
        forms::choice_row(ui, pin, &own, to);
    }
    if !forms::push_button(ui, "Attach", true) {
        return false;
    }
    let number = |i: &usize| part.pins.get(*i).map(|n| n.number.clone());
    let nodes: Option<Vec<String>> = to.iter().map(number).collect();
    let Some(nodes) = nodes else {
        s.notice = Some("Choose a pin for every row.".into());
        return false;
    };
    let q = json!({"id": id, "path": m.path.trim(), "name": name, "nodes": nodes});
    s.run("schematic.set_model", q).is_some()
}
fn wire(ui: &mut Ui, s: &mut AppState, d: &Derived, net: &cc_net::Net, items: &[Item]) {
    dock::title(ui, "Net", None);
    let sheet = s.schematic.sheet;
    // The label may sit on another wire of the same net; the selected one goes first.
    let own = items.iter().filter_map(|i| match i {
        Item::Wire(sh, id) => Some((*sh, *id)),
        _ => None,
    });
    let here = own
        .chain(net.wires.iter().copied())
        .filter(|w| w.0 == sheet);
    let here: Vec<WireId> = here.map(|w| w.1).collect();
    let wires = d.project.sheets.get(&sheet).map(|x| &x.wires);
    let name = |w: &WireId| Some((*w, wires?.get(w)?.net_name.clone()?));
    let label = here.iter().find_map(name);
    let at = label.or_else(|| Some((*here.first()?, String::new())));
    dock::rows(ui, |ui| {
        match at {
            Some((wire, old)) => {
                let mut now = old.clone();
                if forms::text_row(ui, "Name", &mut now) && now.trim() != old {
                    let q = json!({"sheet": sheet, "wire": wire, "name": now.trim()});
                    let reply = s.run("net.rename", q);
                    super::report_cut(s, reply.as_slice());
                }
                if old.is_empty() {
                    forms::info_row(ui, "Known as", cc_canvas::net_label(&net.name));
                }
            }
            None => forms::info_row(ui, "Name", cc_canvas::net_label(&net.name)),
        }
        forms::info_row(ui, "Wires", &net.wires.len().to_string());
    });
    let title = format!("Pins ({})", net.pins.len());
    let mut go = None;
    dock::section(ui, &title, |ui| {
        if net.pins.is_empty() {
            dock::empty(ui, "No pin is connected to this net yet.", None);
        }
        for (sh, r) in net.pins.iter().take(PINS) {
            let on = d.flat.sheets.get(sh);
            let Some(y) = on.and_then(|x| x.symbols.get(&r.symbol)) else {
                continue;
            };
            let part = d.project.parts.get(&y.part);
            let pin = part.and_then(|x| x.pins.iter().find(|n| n.number == r.pin));
            let title = format!("{}.{}", y.designator, r.pin);
            let entry = Entry {
                icon: "pin",
                title: &title,
                detail: pin.map_or("", |n| &n.name),
                ..Default::default()
            };
            if tree::entry(ui, &entry).clicked() {
                go = Some(r.symbol);
            }
        }
        let more = net.pins.len().saturating_sub(PINS);
        if more > 0 {
            dock::empty(ui, &format!("and {more} more"), None);
        }
    });
    if let Some((u, id)) = go.and_then(|id| d.project.drawn(id)) {
        select_symbol(s, &d.project, u.drawing, id);
        s.schematic.channel = Some(u.id);
    }
}
fn child(ui: &mut Ui, s: &mut AppState, d: &Derived, on: SheetId, id: SheetId) {
    let p = &d.project;
    let parent = p.sheets.get(&on);
    let found = parent.and_then(|x| x.children.iter().find(|c| c.sheet == id));
    let (Some(c), Some(sheet)) = (found, p.sheets.get(&id)) else {
        return;
    };
    dock::title(ui, "Child sheet", None);
    dock::rows(ui, |ui| {
        let mut name = sheet.name.clone();
        if forms::text_row(ui, "Name", &mut name) && name.trim() != sheet.name {
            s.run(
                "schematic.sheet_set",
                json!({"sheet": id, "name": name.trim()}),
            );
        }
        let drawing = p.sheets.get(&p.drawing(id)).unwrap_or(sheet);
        if sheet.same_as.is_some() {
            forms::info_row(ui, "Shows", &drawing.name);
        }
        let mut channels = Some(f64::from(c.repeat.max(1)));
        if forms::number_row(ui, "Channels", &mut channels, "")
            && let Some(n) = channels
        {
            let n = n.round().clamp(1.0, f64::from(MAX_REPEAT)) as u16;
            let reply = s.run("schematic.sheet_set", json!({"sheet": id, "channels": n}));
            super::report_cut(s, reply.as_slice());
        }
        forms::info_row(ui, "Components", &count(p, drawing));
        if forms::push_button(ui, "Open sheet", false) {
            go_to(s, id);
        }
        if forms::push_button(ui, "Use this sheet again", false) {
            let base = drawing.name.clone();
            super::action(s, "tool.sheet");
            s.schematic.same_as = Some(p.drawing(id));
            s.schematic.name = ('B'..='Z')
                .map(|n| format!("{base} {n}"))
                .find(|n| p.sheets.values().all(|x| x.name != *n))
                .unwrap_or_default();
        }
    });
    if c.repeat > 0 {
        let text = "Name a port Repeat(IN) to give every channel its own net on a bus such as IN[1..4]. Any other port joins all channels.";
        dock::note(ui, Tone::Plain, text);
    }
    if d.uses.iter().filter(|u| u.drawing == p.drawing(id)).count() > 1 {
        layout(ui, s, d, p.drawing(id));
    }
    dock::section(ui, &format!("Ports ({})", c.ports.len()), |ui| {
        if c.ports.is_empty()
            && dock::empty(
                ui,
                "A port joins a wire here with a net on the child sheet.",
                Some("Add a port"),
            )
        {
            super::action(s, "tool.port");
        }
        for (name, _) in &c.ports {
            ui.horizontal(|ui| {
                ui.label(name);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .push_id(name, |ui| forms::push_button(ui, "Remove", false))
                        .inner
                    {
                        s.run("schematic.port_delete", json!({"sheet": id, "name": name}));
                    }
                });
            });
        }
    });
}
pub(super) fn separate(s: &mut AppState, channel: &str) {
    let Some(v) = s.run("channel.separate", json!({"channel": channel})) else {
        return;
    };
    s.schematic.channel = None;
    let made = serde_json::from_value(v["sheet"].clone()).ok();
    let parent = made.and_then(|id| super::parent(s.session.project(), id));
    if let (Some(id), Some(up)) = (made, parent) {
        go_to(s, up);
        s.schematic.selected = vec![Item::Sheet(up, id)];
    }
    s.notice = Some(format!(
        "{channel} has a sheet of its own now. Its parts keep their names and their place on the board."
    ));
}
/// One finished channel is the pattern for the others.
fn layout(ui: &mut Ui, s: &mut AppState, d: &Derived, drawing: SheetId) {
    let own: Vec<&Use> = d.uses.iter().filter(|u| u.drawing == drawing).collect();
    let names: Vec<&str> = own.iter().map(|u| u.name.as_str()).collect();
    dock::section(ui, "Board layout", |ui| {
        let chosen = own.iter().position(|u| Some(u.id) == s.schematic.channel);
        let mut now = chosen.unwrap_or(0);
        dock::rows(ui, |ui| {
            if forms::choice_row(ui, "Finished", &names, &mut now) {
                s.schematic.channel = own.get(now).map(|u| u.id);
            }
            if forms::push_button(ui, "Copy layout to other channels", false)
                && let Some(from) = own.get(now)
            {
                super::copy_layout(s, &from.name);
            }
            if let Some(u) = own.get(now)
                && forms::push_button(ui, &format!("Give {} a sheet of its own", u.name), false)
            {
                separate(s, &u.name);
            }
        });
    });
}
fn shape(ui: &mut Ui, s: &mut AppState, p: &Project, sheet: SheetId, id: ShapeId) {
    let Some(d) = p.sheets.get(&sheet).and_then(|x| x.shapes.get(&id)) else {
        return;
    };
    let mut new = d.clone();
    let mut changed = false;
    let title = match &d.kind {
        DrawingKind::Text { .. } => "Text",
        DrawingKind::Seg(Seg::Line { .. }) => "Line",
        DrawingKind::Seg(Seg::Arc { .. }) => "Arc",
        DrawingKind::Circle { .. } => "Circle",
        DrawingKind::Poly(q) if q.outer.len() == 4 => "Rectangle",
        DrawingKind::Poly(_) => "Polygon",
    };
    dock::title(ui, title, None);
    dock::rows(ui, |ui| {
        if let DrawingKind::Text {
            text, height, rot, ..
        } = &mut new.kind
        {
            changed |= forms::text_row(ui, "Text", text);
            changed |= millimetres(ui, "Height", height);
            let mut turned = usize::from(rot.0.rem_euclid(180_000) == 90_000);
            if forms::segmented_row(ui, "Direction", &["Across", "Up"], &mut turned) {
                *rot = Angle(90_000 * turned as i32);
                changed = true;
            }
        } else {
            changed |= millimetres(ui, "Line width", &mut new.width);
        }
    });
    if changed && new != *d {
        let q = json!({"id": id, "sheet": sheet, "kind": new.kind, "width": new.width});
        s.run("schematic.shape", q);
    }
}
fn millimetres(ui: &mut Ui, label: &str, v: &mut Nm) -> bool {
    let mut now = Some(v.to_mm());
    let changed = forms::number_row(ui, label, &mut now, "mm");
    if let Some(x) = now.filter(|_| changed) {
        *v = Nm::mm(x);
    }
    changed
}
fn count(p: &Project, sheet: &Sheet) -> String {
    let all = sheet.symbols.iter().filter(|(_, y)| is_component(p, y));
    // The units of a component count once.
    let own: BTreeSet<_> = all.map(|(id, y)| y.group().ok_or(*id)).collect();
    own.len().to_string()
}
/// The signals that go together under one name.
fn harnesses(ui: &mut Ui, s: &mut AppState, p: &Project, c: &mut Props) {
    let words = |t: &str| -> Vec<String> {
        let all = t.split([' ', ',']).filter(|x| !x.is_empty());
        all.map(str::to_owned).collect()
    };
    for (name, list) in &p.harnesses {
        let mut now = list.clone();
        if forms::text_row(ui, name, &mut now) && now != *list {
            let members = words(&now);
            if members.is_empty() {
                s.run("harness.delete", json!({"name": name}));
            } else {
                let q = json!({"name": name, "members": members});
                let reply = s.run("harness.set", q);
                super::report_cut(s, reply.as_slice());
            }
        }
    }
    let (name, list) = &mut c.harness;
    ui.push_id("new harness", |ui| {
        forms::live_field(ui, "Harness", name, false);
        forms::live_field(ui, "Signals", list, false);
        let ready = !name.trim().is_empty() && !list.trim().is_empty();
        let add = ui.add_enabled_ui(ready, |ui| forms::push_button(ui, "Add harness", false));
        if add.inner {
            let q = json!({"name": name.trim(), "members": words(list)});
            if s.run("harness.set", q).is_some() {
                name.clear();
                list.clear();
            }
        }
    });
    let text = "With SPI as SCK MOSI MISO CS, a wire or port named FLASH{SPI} carries FLASH.SCK and the others. An empty list deletes a harness.";
    dock::note(ui, Tone::Plain, text);
}
/// Nothing is selected: the sheet and the title block.
fn document(ui: &mut Ui, s: &mut AppState, c: &mut Props, d: &Derived) {
    let p = &d.project;
    let id = s.schematic.sheet;
    let Some(sheet) = p.sheets.get(&id) else {
        return;
    };
    dock::title(ui, "Sheet", None);
    dock::rows(ui, |ui| {
        let mut name = sheet.name.clone();
        if forms::text_row(ui, "Name", &mut name) && name.trim() != sheet.name {
            s.run(
                "schematic.sheet_set",
                json!({"sheet": id, "name": name.trim()}),
            );
        }
        let old = PAPERS
            .iter()
            .position(|x| x.0 == sheet.paper)
            .unwrap_or(PAPERS.len());
        let mut now = old;
        if forms::choice_row(ui, "Paper", &PAPERS.map(|x| x.1), &mut now)
            && let Some((paper, _)) = PAPERS.get(now)
            && s.run("schematic.set_paper", json!({"sheet": id, "paper": paper}))
                .is_some()
        {
            (s.schematic.fitted, s.schematic.page) = (false, true);
        }
        forms::info_row(ui, "Components", &count(p, sheet));
        let own: Vec<&Use> = d.uses.iter().filter(|u| u.drawing == id).collect();
        if own.len() > 1 {
            let names: Vec<&str> = own.iter().map(|u| u.name.as_str()).collect();
            let chosen = own.iter().position(|u| Some(u.id) == s.schematic.channel);
            let mut now = chosen.unwrap_or(0);
            if forms::choice_row(ui, "Channel", &names, &mut now) {
                s.schematic.channel = own.get(now).map(|u| u.id);
            }
            let text =
                "This drawing is used by every channel in the list; an edit changes all of them.";
            dock::note(ui, Tone::Plain, text);
        }
    });
    // Closed until the project has one.
    let id = ui.scope_id().with(("section", "Harnesses"));
    ui.data_mut(|d| {
        d.get_temp_mut_or(id, !p.harnesses.is_empty());
    });
    dock::section(ui, "Harnesses", |ui| harnesses(ui, s, p, c));
    dock::section(ui, "Title block", |ui| {
        let own = INFO.map(|x| (x.0.to_string(), x.1.to_string()));
        let known = |k: &&String| !INFO.iter().any(|x| x.0 == *k);
        let more = p.info.keys().filter(known).map(|k| (k.clone(), k.clone()));
        for (key, label) in own.into_iter().chain(more) {
            let old = p.info.get(&key).cloned().unwrap_or_default();
            let mut now = old.clone();
            if forms::text_row(ui, &label, &mut now) && now != old {
                s.run("project.set_info", json!({"fields": {key: now.trim()}}));
            }
        }
        if sheet.paper.is_empty() {
            dock::empty(
                ui,
                "Choose a paper size to see the title block on the sheet.",
                None,
            );
        }
    });
}
