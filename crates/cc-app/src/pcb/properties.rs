//! The right dock: the selection's properties, the options of the active tool, or the board.
use super::tools::{layer_checks, layer_row, net_row};
use super::*;
use cc_canvas::board::{Kind, seg_length};
use cc_geom::Seg;
use egui::Ui;

/// How `edit.align` can line items up, with the name of each way.
pub const ALIGN: [(&str, &str); 8] = [
    ("left", "Align left"),
    ("right", "Align right"),
    ("top", "Align top"),
    ("bottom", "Align bottom"),
    ("center_x", "Align horizontal centers"),
    ("center_y", "Align vertical centers"),
    ("distribute_x", "Distribute horizontally"),
    ("distribute_y", "Distribute vertically"),
];
const TURNS: [&str; 4] = ["0°", "90°", "180°", "270°"];

pub fn show(ui: &mut Ui, s: &mut AppState, b: Option<&Board>) {
    let Some(b) = b else {
        dock::title(ui, "Board", None);
        dock::empty(
            ui,
            "The properties of the board appear here once there is one.",
            None,
        );
        return;
    };
    egui::ScrollArea::vertical()
        .id_salt("pcb_properties")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if s.board.tool != "select" {
                return tools::options(ui, s, b);
            }
            let sel = s.board.selected.clone();
            // Text typed for one selection never shows up in another.
            ui.push_id(&sel, |ui| match sel.as_slice() {
                [] => board_panel(ui, s, b),
                [Item::Net(n)] => net_panel(ui, s, b, n),
                [Item::Zone(id)] => zone_panel(ui, s, b, *id),
                [Item::BoardShape(id)] => shape_panel(ui, s, b, *id),
                v if v.iter().all(|i| matches!(i, Item::Track(_) | Item::Via(_))) => {
                    copper_panel(ui, s, b, v);
                }
                v if v
                    .iter()
                    .all(|i| matches!(i, Item::Footprint(_) | Item::Pad(..))) =>
                {
                    part_panel(ui, s, b);
                }
                v => mixed_panel(ui, s, b, v),
            });
        });
}

pub fn net_length(b: &Board, n: &NetName) -> Nm {
    let own = b.tracks.values().filter(|t| t.net.as_ref() == Some(n));
    Nm(own.map(|t| seg_length(&t.seg)).sum::<f64>().round() as i64)
}
/// The value all have in common.
fn same<T: PartialEq>(mut v: impl Iterator<Item = T>) -> Option<T> {
    let first = v.next()?;
    v.all(|x| x == first).then_some(first)
}

fn board_panel(ui: &mut Ui, s: &mut AppState, b: &Board) {
    dock::title(ui, "Board", None);
    if stale(b) {
        tools::refill(ui, s);
    }
    dock::section(ui, "Size", |ui| {
        if cc_canvas::board::outline_size(b).is_none() {
            dock::note(ui, Tone::Warning, "The board has no outline yet.");
        }
        tools::outline_size(ui, s, b);
        if forms::push_button(ui, "Draw outline", false) {
            action(s, "tool.outline");
        }
    });
    dock::section(ui, "Contents", |ui| {
        let thick: i64 = b.layers.iter().map(|l| l.thickness.0).sum();
        let count = |n: usize| n.to_string();
        forms::info_row(ui, "Copper layers", &count(copper_layers(b).count()));
        forms::info_row(ui, "Thickness", &mm(Nm(thick)));
        forms::info_row(ui, "Parts", &count(b.footprints.len()));
        let nets = b.footprints.values().flat_map(|f| f.nets.values());
        let nets = nets.collect::<std::collections::BTreeSet<_>>().len();
        forms::info_row(ui, "Nets", &count(nets));
        forms::info_row(ui, "Tracks", &count(b.tracks.len()));
        forms::info_row(ui, "Vias", &count(b.vias.len()));
        let zones = b.zones.values().filter(|z| !board::is_teardrop(z));
        forms::info_row(ui, "Zones", &count(zones.count()));
    });
    dock::section(ui, "Vias", |ui| {
        let own = b.finish.vias;
        let all = || std::iter::once(own);
        if let Some(f) = finish_rows(ui, all, Some(ViaFinish::default()), "Default") {
            s.run("board.finish", json!({"vias": f}));
        }
        ui.label(own.done().words());
    });
    dock::section(ui, "Setup", |ui| {
        ui.horizontal_wrapped(|ui| {
            for (text, id) in [("Rules", "window.rules"), ("Layer stack", "window.stackup")] {
                if forms::push_button(ui, text, false) {
                    action(s, id);
                }
            }
            if forms::push_button(ui, "Classes", false) {
                rules::open_classes();
            }
        });
    });
    dock::section(ui, "Selection filter", |ui| {
        for (kind, label) in [
            (Kind::Part, "Parts"),
            (Kind::Track, "Tracks"),
            (Kind::Via, "Vias"),
            (Kind::Zone, "Zones"),
            (Kind::Text, "Text and shapes"),
        ] {
            let mut on = !s.board.skip.contains(&kind);
            if forms::check_row(ui, label, &mut on) && !s.board.skip.remove(&kind) {
                s.board.skip.insert(kind);
            }
        }
    });
}

fn align_section(ui: &mut Ui, s: &mut AppState) {
    dock::section(ui, "Align", |ui| {
        let t = Tokens::get(ui.ctx());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (how, label) in ALIGN {
                let icon = match how {
                    "distribute_x" | "distribute_y" => how.to_string(),
                    _ => format!("align_{how}"),
                };
                let size = egui::Vec2::splat(Tokens::CONTROL);
                let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                let ink = if r.hovered() || r.has_focus() {
                    ui.painter().rect_filled(rect, Tokens::RADIUS, t.hover);
                    t.text
                } else {
                    t.text_dim
                };
                cc_look::icons::paint(ui, rect.shrink(6.0), &icon, ink);
                if r.on_hover_text(label).clicked() {
                    action(s, &format!("align.{how}"));
                }
            }
        });
    });
}
fn lock_row(ui: &mut Ui, s: &mut AppState, locked: Option<bool>) {
    let mut i = locked.map_or(usize::MAX, usize::from);
    if forms::segmented_row(ui, "Position", &["Free", "Locked"], &mut i) {
        s.run("edit.lock", json!({"items": lockable(s), "locked": i == 1}));
    }
}
fn lockable(s: &AppState) -> Vec<Item> {
    let mut v = items(s);
    v.retain(|i| matches!(i, Item::Footprint(_) | Item::Track(_) | Item::Via(_)));
    v
}

pub fn show_in_schematic(s: &mut AppState) {
    let p = s.session.project().clone();
    let Some(b) = &p.board else { return };
    let ids = footprints(s);
    let symbols = ids.iter().filter_map(|id| b.footprints.get(id)?.symbol);
    // A part of a channel is drawn on the sheet that all channels share.
    let drawn: Vec<(Use, SymbolId)> = symbols.filter_map(|id| p.drawn(id)).collect();
    let on = drawn.first().map(|x| x.0.id);
    let symbols = drawn.iter().flat_map(|x| p.component(x.1));
    let mut found = None;
    let mut list = Vec::new();
    for id in symbols {
        // Symbols on other sheets than the first one cannot be shown together with it.
        for (sheet, x) in &p.sheets {
            if let Some(y) = x.symbols.get(&id)
                && found.is_none_or(|(k, _)| k == *sheet)
            {
                found = found.or(Some((*sheet, y.at)));
                list.push(Item::Symbol(*sheet, id));
            }
        }
    }
    let Some((sheet, at)) = found else {
        s.notice = Some("This part has no symbol in the schematic".into());
        return;
    };
    crate::schematic::go_to(s, on.unwrap_or(sheet));
    if s.schematic.sheet != sheet {
        crate::schematic::go_to(s, sheet);
    }
    s.schematic.selected = list;
    s.schematic.view.center = (at.x.0 as f64, at.y.0 as f64);
    s.schematic.fitted = true;
    s.go = Some(crate::state::Workspace::Schematic);
}

fn part_panel(ui: &mut Ui, s: &mut AppState, b: &Board) {
    let p = s.session.project().clone();
    let ids = footprints(s);
    let all: Vec<_> = ids
        .iter()
        .filter_map(|id| Some((*id, b.footprints.get(id)?)))
        .collect();
    let one = match all.as_slice() {
        [x] => Some(*x),
        _ => None,
    };
    let flat = p.expanded();
    let symbol = |f: &Placed| {
        let id = f.symbol?;
        flat.sheets.values().find_map(|x| x.symbols.get(&id))
    };
    match one {
        Some((_, f)) if f.designator.is_empty() => dock::title(ui, &f.footprint.name, None),
        Some((_, f)) => dock::title(ui, &f.designator, None),
        None => dock::title(ui, "Parts", Some(all.len())),
    }
    let locked = same(all.iter().map(|x| x.1.locked));
    dock::rows(ui, |ui| {
        if let Some((_, f)) = one
            && let Some((y, id)) = symbol(f).zip(f.symbol)
        {
            let mut name = y.designator.clone();
            let own = p.sheets.values().any(|x| x.symbols.contains_key(&id));
            if !own {
                // Every channel has its name from the one drawing.
                forms::info_row(ui, "Designator", &name);
                if forms::push_button(ui, "Rename in the drawing", false) {
                    show_in_schematic(s);
                }
            } else if forms::text_row(ui, "Designator", &mut name) && name != y.designator {
                let q = json!({"id": id, "key": "designator", "value": name.trim()});
                s.batch(&[
                    ("schematic.set_field".into(), q),
                    ("board.update_from_schematic".into(), json!({})),
                ]);
            }
        }
        let value = |f: &Placed| {
            let v = symbol(f).and_then(|y| y.fields.get("value"));
            v.unwrap_or(&f.value).clone()
        };
        let text = same(all.iter().map(|x| value(x.1))).unwrap_or_else(|| "Mixed".into());
        forms::info_row(ui, "Value", if text.is_empty() { "—" } else { &text });
        let name = same(all.iter().map(|x| x.1.footprint.name.as_str()));
        forms::info_row(ui, "Footprint", name.unwrap_or("Mixed"));
        if let Some((_, f)) = one {
            // A hole is a footprint of a single drilled pad.
            if let [Pad { drill: Some(d), .. }] = f.footprint.pads.as_slice() {
                let plated = if d.plated { "plated" } else { "not plated" };
                forms::info_row(ui, "Hole", &format!("{}, {plated}", mm(d.size.x)));
            }
        }
        let linked = all.iter().any(|x| x.1.symbol.is_some());
        if linked && forms::push_button(ui, "Show in schematic", false) {
            action(s, "show.schematic");
        }
    });
    dock::section(ui, "Placement", |ui| {
        ui.add_enabled_ui(locked == Some(false), |ui| {
            if let Some((id, f)) = one {
                let (mut x, mut y) = (Some(f.at.x), Some(f.at.y));
                let hit = length_row(ui, "X", &mut x) | length_row(ui, "Y", &mut y);
                if hit && let (Some(x), Some(y)) = (x, y) {
                    parts::shift(s, &[Item::Footprint(id)], Pt { x, y } - f.at, 0);
                }
            }
            let turn = |f: &Placed| f.rot.0.rem_euclid(360_000);
            let rot = same(all.iter().map(|x| turn(x.1)));
            let quarter = rot.filter(|r| r % 90_000 == 0).map(|r| r as usize / 90_000);
            let mut i = quarter.unwrap_or(usize::MAX);
            if let Some(r) = rot.filter(|_| quarter.is_none()) {
                forms::info_row(ui, "Angle now", &format!("{}°", f64::from(r) / 1000.0));
            }
            if forms::segmented_row(ui, "Rotation", &TURNS, &mut i) {
                let start = s.session.undo_depth();
                for (id, f) in &all {
                    let by = (i as i32 * 90_000 - turn(f)).rem_euclid(360_000);
                    let turns = (by / 90_000) as usize;
                    parts::shift(s, &[Item::Footprint(*id)], Pt::default(), turns);
                }
                if s.session.undo_depth() > start + 1 {
                    s.session.squash(start);
                }
            }
            let side = same(all.iter().map(|x| x.1.back));
            let mut i = side.map_or(usize::MAX, usize::from);
            if forms::segmented_row(ui, "Side", &["Top", "Bottom"], &mut i) {
                let wrong = all.iter().filter(|x| usize::from(x.1.back) != i);
                let cmds: Vec<_> = wrong
                    .map(|x| ("board.flip".to_string(), json!({"id": x.0})))
                    .collect();
                if let Some(v) = s.batch(&cmds) {
                    v.iter().for_each(|v| parts::tell(s, v));
                }
            }
        });
        if locked == Some(false) && forms::push_button(ui, "Move by…", false) {
            action(s, "window.move");
        }
        lock_row(ui, s, locked);
        forms::check_row(ui, "Tracks follow the part", &mut s.prefs.drag_tracks);
    });
    if all.len() > 1 {
        align_section(ui, s);
    }
    if let Some((id, f)) = one {
        exact::thermal(ui, s, id, f);
    }
    if let Some((_, f)) = one.filter(|x| !x.1.nets.is_empty()) {
        dock::section(ui, "Pins", |ui| {
            for q in f.footprint.pads.iter().take(64) {
                if q.number.is_empty() {
                    continue;
                }
                let net = f.nets.get(&q.number).map_or("not connected", net_label);
                forms::info_row(ui, &q.number, net);
            }
            if f.footprint.pads.len() > 64 {
                ui.label(cc_look::text::count(
                    f.footprint.pads.len() - 64,
                    "more pin",
                ));
            }
        });
    }
}

/// Solder mask and filling of vias; the parameters of the command when something was chosen. `usual`: what a via
/// gets that says nothing.
pub(super) fn finish_rows<I: Iterator<Item = ViaFinish>>(
    ui: &mut Ui,
    all: impl Fn() -> I,
    usual: Option<ViaFinish>,
    unsaid: &str,
) -> Option<Value> {
    const SIDE: [&str; 2] = ["covered", "open"];
    const HOLE: [&str; 4] = ["empty", "plugged", "filled", "capped"];
    let done = usual.map(ViaFinish::done);
    let side = |c: Option<Cover>| c.map_or(0, |c| 1 + usize::from(c == Cover::Open));
    let hole = |h: Option<Hole>| h.map_or(0, |h| 1 + h as usize);
    /// The label, the parameter, the choice now, the usual one, and the words.
    type Row<'a> = (
        &'a str,
        &'a str,
        Option<usize>,
        Option<usize>,
        &'a [&'a str],
    );
    let rows: [Row; 3] = [
        (
            "Mask, front",
            "front",
            same(all().map(|f| side(f.front))),
            done.map(|d| usize::from(d.open[0])),
            &SIDE,
        ),
        (
            "Mask, back",
            "back",
            same(all().map(|f| side(f.back))),
            done.map(|d| usize::from(d.open[1])),
            &SIDE,
        ),
        (
            "Hole",
            "hole",
            same(all().map(|f| hole(f.hole))),
            done.map(|d| d.hole as usize),
            &HOLE,
        ),
    ];
    let mut out = None;
    for (label, key, now, base, words) in rows {
        let base = base.map_or(String::new(), |i| format!(": {}", words[i]));
        let first = format!("{unsaid}{base}");
        let names = words.iter().map(|w| match *w {
            "covered" => "Covered",
            "open" => "Open",
            "empty" => "Empty",
            "plugged" => "Plugged",
            "filled" => "Filled",
            _ => "Filled and capped",
        });
        let names: Vec<&str> = std::iter::once(first.as_str()).chain(names).collect();
        let mut i = now.unwrap_or(usize::MAX);
        if forms::choice_row(ui, label, &names, &mut i) {
            let word = i.checked_sub(1).and_then(|i| words.get(i));
            out = Some(json!({key: word.unwrap_or(&"default")}));
        }
    }
    out
}
/// Tracks, vias, or both.
fn copper_panel(ui: &mut Ui, s: &mut AppState, b: &Board, sel: &[Item]) {
    let tracks: Vec<_> = (sel.iter())
        .filter_map(|i| match i {
            Item::Track(id) => b.tracks.get(id),
            _ => None,
        })
        .collect();
    let vias: Vec<_> = (sel.iter())
        .filter_map(|i| match i {
            Item::Via(id) => b.vias.get(id),
            _ => None,
        })
        .collect();
    let title = match (tracks.len(), vias.len()) {
        (1, 0) => "Track",
        (_, 0) => "Tracks",
        (0, 1) => "Via",
        (0, _) => "Vias",
        _ => "Tracks and vias",
    };
    dock::title(ui, title, (sel.len() > 1).then_some(sel.len()));
    let locked = same(sel.iter().filter_map(|i| is_locked(b, i)));
    let nets = tracks
        .iter()
        .map(|t| &t.net)
        .chain(vias.iter().map(|v| &v.net));
    let net = same(nets.clone()).cloned().flatten();
    let copper: Vec<_> = copper_layers(b).collect();
    let p = s.session.project().clone();
    let rules = p.via_rules();
    let mut q = json!({});
    dock::rows(ui, |ui| {
        let mut change = |key: &str, v: Value| q[key] = v;
        ui.add_enabled_ui(locked == Some(false), |ui| {
            let mut now = net.clone();
            if net_row(ui, "Net", &mut now) {
                change("net", json!(now));
            }
            let mut size = |ui: &mut Ui, label, key: &str, was: Option<Nm>| {
                let mut v = was;
                if length_row(ui, label, &mut v)
                    && let Some(v) = v.filter(|v| v.0 > 0)
                {
                    change(key, json!(v));
                }
            };
            if !tracks.is_empty() {
                size(ui, "Width", "width", same(tracks.iter().map(|t| t.width)));
            }
            if !vias.is_empty() {
                size(ui, "Diameter", "size", same(vias.iter().map(|v| v.size)));
                size(ui, "Drill", "drill", same(vias.iter().map(|v| v.drill)));
            }
            let mut layer = |ui: &mut Ui, label, key: &str, was: Option<LayerId>| {
                let mut l = was.unwrap_or(LayerId(u16::MAX));
                if layer_row(ui, label, &copper, &mut l) {
                    change(key, json!(l));
                }
            };
            if !tracks.is_empty() {
                layer(ui, "Layer", "layer", same(tracks.iter().map(|t| t.layer)));
            }
            if !vias.is_empty() && copper.len() > 2 {
                layer(
                    ui,
                    "From layer",
                    "from",
                    same(vias.iter().map(|v| v.from.min(v.to))),
                );
                layer(
                    ui,
                    "To layer",
                    "to",
                    same(vias.iter().map(|v| v.from.max(v.to))),
                );
            }
        });
        if !vias.is_empty() {
            let outer = |v: &&Via| [v.from.min(v.to), v.from.max(v.to)] == [F_CU, B_CU];
            let kind = |v: &Via| match (v.from.min(v.to) == F_CU, v.from.max(v.to) == B_CU) {
                (true, true) => "Through",
                (false, false) => "Buried",
                _ => "Blind",
            };
            let text = same(vias.iter().map(|v| kind(v))).unwrap_or("Mixed");
            forms::info_row(ui, "Type", text);
            ui.add_enabled_ui(locked == Some(false), |ui| {
                let own = || vias.iter().map(|v| v.finish);
                let usual = same(vias.iter().map(|v| rules.base(v.net.as_ref())));
                if let Some(f) = finish_rows(ui, own, usual, "Default") {
                    q["finish"] = f;
                }
            });
            let done = same(vias.iter().map(|v| rules.of(v).words())).unwrap_or("Mixed");
            ui.label(done);
            if !vias.iter().all(outer) {
                ui.label("Blind and buried vias cost more. Ask the board maker first.");
            }
        }
        if let [v] = vias.as_slice()
            && tracks.is_empty()
        {
            let at = format!("{:.3}, {:.3} mm", v.at.x.to_mm(), v.at.y.to_mm());
            forms::info_row(ui, "At", &at);
        }
        if !tracks.is_empty() {
            let len: f64 = tracks.iter().map(|t| seg_length(&t.seg)).sum();
            forms::info_row(ui, "Length", &length(Nm(len.round() as i64)));
            if let Some(n) = &net {
                forms::info_row(ui, "Net length", &length(net_length(b, n)));
            }
        }
        lock_row(ui, s, locked);
    });
    if q.as_object().is_some_and(|q| !q.is_empty()) {
        q["items"] = json!(sel);
        if let Some(v) = s.run("route.set", q) {
            parts::tell(s, &v);
        }
    }
    dock::section(ui, "Connection", |ui| {
        ui.horizontal_wrapped(|ui| {
            for (id, label) in [
                ("select.connected", "Select connected"),
                ("select.net", "Select net"),
                ("delete.connection", "Delete connection"),
            ] {
                if (id != "select.net" || net.is_some()) && forms::push_button(ui, label, false) {
                    action(s, id);
                }
            }
        });
    });
}

fn zone_panel(ui: &mut Ui, s: &mut AppState, b: &Board, id: ZoneId) {
    let Some(z) = b.zones.get(&id) else { return };
    dock::title(ui, if z.keepout { "Keepout" } else { "Copper zone" }, None);
    let (mut net, mut layers) = (z.net.clone(), z.layers.clone());
    let mut priority = Some(f64::from(z.priority));
    let mut hit = false;
    dock::rows(ui, |ui| {
        if !z.keepout {
            hit |= net_row(ui, "Net", &mut net);
            hit |= forms::number_row(ui, "Priority", &mut priority, "");
            // The engine keeps the exact number to itself.
            forms::info_row(ui, "Clearance", "from the design rules");
        }
        forms::info_row(ui, "Corners", &z.outline.len().to_string());
    });
    dock::section(ui, "Layers", |ui| hit |= layer_checks(ui, b, &mut layers));
    if hit {
        let mut q = json!({"id": id, "layers": layers, "outline": z.outline});
        if !z.keepout {
            q["priority"] = json!(priority.unwrap_or(0.0).round().clamp(0.0, 999_999.0) as u32);
            if let Some(n) = net {
                q["net"] = json!(n);
            }
        }
        s.run("zone.set", q);
    }
    if !z.keepout {
        if z.filled_at.is_none() {
            tools::refill(ui, s);
        } else {
            dock::note(ui, Tone::Good, "The copper is up to date.");
        }
    }
}

fn shape_panel(ui: &mut Ui, s: &mut AppState, b: &Board, id: ShapeId) {
    let Some(d) = b.drawings.get(&id) else { return };
    let mut d = d.clone();
    let name = match &d.kind {
        DrawingKind::Text { .. } => "Text",
        DrawingKind::Seg(Seg::Line { .. }) => "Line",
        DrawingKind::Seg(Seg::Arc { .. }) => "Arc",
        DrawingKind::Circle { .. } => "Circle",
        DrawingKind::Poly(_) => "Shape",
    };
    if let Some(m) = b.dimensions.iter().find(|m| m.drawings.contains(&id)) {
        return exact::dimension(ui, s, b, m);
    }
    dock::title(ui, name, None);
    let mut hit = false;
    let point = |ui: &mut Ui, x: &str, y: &str, q: &mut Pt| {
        let (mut a, mut b) = (Some(q.x), Some(q.y));
        let hit = length_row(ui, x, &mut a) | length_row(ui, y, &mut b);
        if let (Some(x), Some(y)) = (a, b) {
            *q = Pt { x, y };
        }
        hit
    };
    dock::rows(ui, |ui| {
        match &mut d.kind {
            DrawingKind::Text {
                at,
                text,
                height,
                rot,
            } => {
                hit |= forms::text_row(ui, "Text", text) && !text.trim().is_empty();
                let mut h = Some(*height);
                if length_row(ui, "Height", &mut h) {
                    *height = h.unwrap_or(*height);
                    d.width = Nm(height.0 / 8);
                    hit = true;
                }
                let mut a = Some(f64::from(rot.0) / 1000.0);
                if forms::number_row(ui, "Rotation", &mut a, "°") {
                    let a = a.unwrap_or(0.0).rem_euclid(360.0);
                    *rot = Angle((a * 1000.0).round() as i32);
                    hit = true;
                }
                hit |= point(ui, "X", "Y", at);
            }
            DrawingKind::Seg(Seg::Line { a, b }) => {
                hit |= point(ui, "Start X", "Start Y", a);
                hit |= point(ui, "End X", "End Y", b);
            }
            DrawingKind::Circle { c, r } => {
                hit |= point(ui, "Center X", "Center Y", c);
                let mut v = Some(*r);
                if length_row(ui, "Radius", &mut v) {
                    *r = v.unwrap_or(*r);
                    hit = true;
                }
            }
            _ => {}
        }
        let text = matches!(d.kind, DrawingKind::Text { .. });
        if !text {
            let mut w = Some(d.width);
            if length_row(ui, "Line width", &mut w) {
                d.width = w.unwrap_or(d.width);
                hit = true;
            }
        }
        hit |= layer_row(ui, "Layer", &tools::drawing_layers(b, text), &mut d.layer);
    });
    if hit {
        s.run(
            "board.shape",
            json!({"id": id, "layer": d.layer, "width": d.width, "kind": d.kind}),
        );
    }
}

fn net_panel(ui: &mut Ui, s: &mut AppState, b: &Board, n: &NetName) {
    dock::title(ui, net_label(n), None);
    dock::rows(ui, |ui| {
        let p = s.session.project();
        let class = p.classes.values().find(|c| c.nets.contains(n));
        forms::info_row(ui, "Class", class.map_or("none", |c| &c.name));
        let pads = b.footprints.values().flat_map(|f| f.nets.values());
        forms::info_row(ui, "Pads", &pads.filter(|x| *x == n).count().to_string());
        let vias = b.vias.values().filter(|v| v.net.as_ref() == Some(n));
        forms::info_row(ui, "Vias", &vias.count().to_string());
        forms::info_row(ui, "Track length", &length(net_length(b, n)));
        let open = local(|l| {
            let known = l.check.is_current(s.session.project());
            known.then(|| l.open.get(n).copied().unwrap_or(0))
        });
        let open = open.map_or("checking…".into(), |n| n.to_string());
        forms::info_row(ui, "Unrouted", &open);
    });
    nets::sections(ui, s, b, n);
    dock::section(ui, "Actions", |ui| {
        ui.horizontal_wrapped(|ui| {
            if forms::push_button(ui, "Route this net", false) {
                let cmds = vec![("route.auto".to_string(), json!({"nets": [n]}))];
                s.start("Routing…", cmds, false, Default::default(), Done::Route);
            }
            if forms::push_button(ui, "Tune length", false) {
                action(s, "tool.tune");
            }
            let own = |t: &Track| t.net.as_ref() == Some(n) && !t.locked;
            let tracks = b.tracks.iter().filter(|(_, t)| own(t));
            let list: Vec<_> = tracks.map(|(id, _)| Item::Track(*id)).collect();
            if !list.is_empty() && forms::push_button(ui, "Remove tracks", false) {
                s.run("edit.delete", json!({"items": list}));
            }
        });
    });
}

fn mixed_panel(ui: &mut Ui, s: &mut AppState, b: &Board, sel: &[Item]) {
    dock::title(ui, "Selection", Some(sel.len()));
    dock::rows(ui, |ui| {
        for (label, is) in [
            (
                "Parts",
                (|i| matches!(i, Item::Footprint(_))) as fn(&Item) -> bool,
            ),
            ("Tracks", |i| matches!(i, Item::Track(_))),
            ("Vias", |i| matches!(i, Item::Via(_))),
            ("Zones", |i| matches!(i, Item::Zone(_))),
            ("Text and shapes", |i| matches!(i, Item::BoardShape(_))),
        ] {
            let n = sel.iter().filter(|i| is(i)).count();
            if n > 0 {
                forms::info_row(ui, label, &n.to_string());
            }
        }
        if !lockable(s).is_empty() {
            let locked = same(sel.iter().filter_map(|i| is_locked(b, i)));
            lock_row(ui, s, locked);
        }
        if forms::push_button(ui, "Delete", false) {
            action(s, "delete");
        }
    });
    align_section(ui, s);
}
