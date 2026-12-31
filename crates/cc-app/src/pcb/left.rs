//! The left dock: layers, components, nets and check results.
use super::{color, local, reveal, select_item};
use crate::state::AppState;
use cc_canvas::board;
use cc_look::{Tokens, fonts, icons};
use cc_model::*;
use cc_ui::{dock, forms, shell::Tone};
use egui::{Color32, Rect, Response, ScrollArea, Sense, Ui, WidgetInfo, pos2, vec2};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Shown {
    #[default]
    Layers,
    Components,
    Nets,
    Checks,
}
const TABS: [(Shown, &str); 4] = [
    (Shown::Layers, "Layers"),
    (Shown::Components, "Parts"),
    (Shown::Nets, "Nets"),
    (Shown::Checks, "Checks"),
];
#[derive(Default)]
pub struct Left {
    pub tab: Shown,
    parts: String,
    nets: String,
    checks: String,
    /// The findings that match the filter, worst first; and what they were worked out for.
    found: Option<(Arc<Project>, String, Vec<usize>)>,
}

#[derive(Default)]
struct Row<'a> {
    label: &'a str,
    end: &'a str,
    /// A square in the layer's color.
    swatch: Option<Color32>,
    icon: Option<(&'static str, Color32)>,
    visible: Option<bool>,
    selected: bool,
    dim: bool,
}
/// One 24 pt line. The second value: the eye was clicked.
fn row(ui: &mut Ui, r: &Row) -> (Response, bool) {
    let t = Tokens::get(ui.ctx());
    let size = vec2(ui.available_width(), Tokens::ROW);
    let (rect, hit) = ui.allocate_exact_size(size, Sense::click());
    hit.widget_info(|| WidgetInfo::selected(egui::Role::ListItem, true, r.selected, r.label));
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let ground = rect.shrink2(vec2(4.0, 0.0));
    if r.selected {
        p.rect_filled(ground, Tokens::RADIUS, t.accent_soft);
    } else if hit.hovered() || hit.has_focus() {
        p.rect_filled(ground, Tokens::RADIUS, t.hover);
    }
    let y = rect.center().y;
    let mut x = rect.left() + Tokens::PAD;
    let mark = Rect::from_center_size(pos2(x + 6.0, y), vec2(11.0, 11.0));
    if let Some(c) = r.swatch {
        let edge = egui::Stroke::new(1.0, t.control_border);
        p.rect(mark, 2, c, edge, egui::StrokeKind::Outside);
        x += 20.0;
    } else if let Some((icon, c)) = r.icon {
        icons::paint(ui, mark.expand(1.5), icon, c);
        x += 20.0;
    }
    let mut right = rect.right() - Tokens::PAD;
    let mut eye = false;
    if let Some(on) = r.visible {
        let at = Rect::from_center_size(pos2(right - 8.0, y), vec2(16.0, 16.0));
        let e = ui.interact(at.expand(4.0), hit.id.with("eye"), Sense::click());
        e.widget_info(|| {
            let name = format!("Show {}", r.label);
            WidgetInfo::selected(egui::Role::CheckBox, true, on, name)
        });
        let ink = if e.hovered() || e.has_focus() {
            t.text
        } else {
            t.text_dim
        };
        icons::paint(ui, at, if on { "eye" } else { "eye_off" }, ink);
        eye = e.on_hover_text(if on { "Hide" } else { "Show" }).clicked();
        right -= 24.0;
    }
    if !r.end.is_empty() {
        let mut job =
            egui::text::LayoutJob::simple_singleline(r.end.into(), fonts::body(), t.text_dim);
        // The name comes first.
        job.wrap = egui::text::TextWrapping::truncate_at_width((right - x).max(0.0) * 0.7);
        let text = p.layout_job(job);
        right -= text.size().x;
        p.galley(pos2(right, y - text.size().y / 2.0), text, t.text_dim);
        right -= Tokens::GAP;
    }
    let ink = if r.dim { t.text_dim } else { t.text };
    let mut job = egui::text::LayoutJob::simple_singleline(r.label.into(), fonts::body(), ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - x).max(0.0));
    let text = p.layout_job(job);
    let cut = text.elided;
    p.galley(pos2(x, y - text.size().y / 2.0), text, ink);
    let hit = if cut { hit.on_hover_text(r.label) } else { hit };
    (hit, eye)
}
/// Draws only the rows in view.
fn list(ui: &mut Ui, id: &str, n: usize, mut each: impl FnMut(&mut Ui, usize)) {
    ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, true])
        .show_rows(ui, Tokens::ROW, n, |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            range.for_each(|i| each(ui, i));
        });
}
pub fn matches(filter: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    let filter = filter.to_lowercase();
    filter.split_whitespace().all(|w| text.contains(w))
}

/// Brings a page of the dock forward.
pub fn open(s: &mut AppState, tab: Shown) {
    s.prefs.left_dock = true;
    local(|l| l.left.tab = tab);
}
pub fn show(ui: &mut Ui, s: &mut AppState, b: Option<&Board>) {
    let now = local(|l| l.left.tab);
    let mut i = TABS.iter().position(|t| t.0 == now).unwrap_or(0);
    dock::tabs(ui, &TABS.map(|t| t.1), &mut i);
    let tab = TABS[i].0;
    local(|l| l.left.tab = tab);
    let Some(b) = b else {
        dock::empty(ui, "There is no board yet.", None);
        return;
    };
    match tab {
        Shown::Layers => layers(ui, s, b),
        Shown::Components => parts(ui, s, b),
        Shown::Nets => nets(ui, s, b),
        Shown::Checks => checks(ui, s),
    }
}

fn layers(ui: &mut Ui, s: &mut AppState, b: &Board) {
    let copper = |l: &&Layer| l.kind == LayerKind::Copper;
    let one = |ui: &mut Ui, s: &mut AppState, l: &Layer, copper: bool| {
        let r = Row {
            label: &l.name,
            end: if copper && l.id == s.board.active {
                "active"
            } else {
                ""
            },
            swatch: Some(color(l.id)),
            visible: Some(!s.board.hidden.contains(&l.id)),
            selected: copper && l.id == s.board.active,
            dim: !s.board.shows(l.id),
            ..Default::default()
        };
        let (hit, eye) = row(ui, &r);
        if eye && !s.board.hidden.remove(&l.id) {
            s.board.hidden.insert(l.id);
        } else if hit.clicked() && copper {
            s.board.active = l.id;
        }
    };
    ScrollArea::vertical()
        .id_salt("pcb_layers")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            dock::list_section(ui, "Copper", |ui| {
                b.layers
                    .iter()
                    .filter(copper)
                    .for_each(|l| one(ui, s, l, true));
            });
            dock::list_section(ui, "Other layers", |ui| {
                // KiCad boards bring dozens of user layers; an empty one has nothing to show or hide.
                let drawn: std::collections::BTreeSet<LayerId> = b
                    .outline
                    .iter()
                    .chain(b.drawings.values())
                    .chain(b.footprints.values().flat_map(|f| &f.footprint.drawings))
                    .map(|d| d.layer)
                    .collect();
                let other = |l: &&Layer| match l.kind {
                    LayerKind::Copper | LayerKind::Dielectric => false,
                    LayerKind::User => drawn.contains(&l.id),
                    _ => true,
                };
                b.layers
                    .iter()
                    .filter(other)
                    .for_each(|l| one(ui, s, l, false));
            });
            dock::section(ui, "View", |ui| {
                forms::check_row(
                    ui,
                    &format!(
                        "Active copper layer only   {}",
                        cc_ui::shell::keycap("Shift+S")
                    ),
                    &mut s.board.single,
                );
                forms::check_row(ui, "Grid", &mut s.prefs.board_grid);
            });
        });
}

/// The parts beside the board, in the order of the schematic; a click hangs one on the pointer.
fn unplaced(ui: &mut Ui, s: &mut AppState, b: &Board) {
    let all = super::parts::unplaced(s);
    if all.is_empty() {
        return;
    }
    dock::list_section(ui, &format!("Not on the board ({})", all.len()), |ui| {
        dock::rows(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if forms::push_button(ui, "Place one by one", true) {
                    super::action(s, "tool.place");
                }
                if forms::push_button(ui, "Arrange", false) {
                    s.board.selected.clear();
                    super::action(s, "board.arrange");
                }
            });
        });
        let room = (all.len() as f32 * Tokens::ROW).min(168.0);
        ui.allocate_ui(vec2(ui.available_width(), room), |ui| {
            list(ui, "pcb_unplaced", all.len(), |ui, i| {
                let Some(f) = b.footprints.get(&all[i]) else {
                    return;
                };
                let t = Tokens::get(ui.ctx());
                // Without the library.
                let kind = f.footprint.name.rsplit(':').next().unwrap_or("");
                let r = Row {
                    label: &f.designator,
                    end: kind,
                    icon: Some(("component", t.text_dim)),
                    selected: s.board.selected.contains(&Item::Footprint(all[i])),
                    ..Default::default()
                };
                let hit = row(ui, &r).0.on_hover_text("Place it with the pointer");
                if hit.clicked() {
                    super::parts::pick_up(s, Some(all[i]));
                }
            });
        });
    });
}
fn parts(ui: &mut Ui, s: &mut AppState, b: &Board) {
    unplaced(ui, s, b);
    let mut filter = local(|l| std::mem::take(&mut l.left.parts));
    dock::filter(ui, "Filter parts", &mut filter);
    let mut found: Vec<_> = b
        .footprints
        .iter()
        .filter(|(_, f)| matches(&filter, &format!("{} {}", f.designator, f.footprint.name)))
        .collect();
    // "R2" before "R10".
    found.sort_by_cached_key(|(_, f)| {
        let d = f.designator.as_str();
        let stem = d.trim_end_matches(|c: char| c.is_ascii_digit());
        (stem.to_owned(), d[stem.len()..].parse::<u64>().unwrap_or(0))
    });
    if found.is_empty() {
        let text = if b.footprints.is_empty() {
            "No parts on the board. Give the symbols footprints and update the board from the schematic."
        } else {
            "No part matches the filter."
        };
        dock::empty(ui, text, None);
    }
    list(ui, "pcb_parts", found.len(), |ui, i| {
        let (id, f) = found[i];
        let item = Item::Footprint(*id);
        let t = Tokens::get(ui.ctx());
        let r = Row {
            label: if f.designator.is_empty() {
                &f.footprint.name
            } else {
                &f.designator
            },
            end: match (f.locked, f.back) {
                (true, true) => "bottom, locked",
                (true, false) => "locked",
                (false, true) => "bottom",
                _ => "",
            },
            icon: Some(("component", t.text_dim)),
            selected: s.board.selected.contains(&item),
            ..Default::default()
        };
        let hit = row(ui, &r).0;
        if hit.clicked() {
            select_item(ui, s, item);
            reveal(s, f.at);
        }
    });
    local(|l| l.left.parts = filter);
}

fn nets(ui: &mut Ui, s: &mut AppState, b: &Board) {
    let mut filter = local(|l| std::mem::take(&mut l.left.nets));
    dock::filter(ui, "Filter nets and classes", &mut filter);
    super::nets::list(ui, s, b, &filter);
    local(|l| l.left.nets = filter);
}

/// Selects what the finding is about and shows it.
pub fn show_finding(s: &mut AppState, i: usize) {
    let Some(f) = s.board.findings.get(i) else {
        return;
    };
    let item = f.subjects.first().cloned();
    let b = s.session.project().board.as_ref();
    let at = f.at.or_else(|| board::locate(b?, item.as_ref()?));
    s.board.selected = item.into_iter().collect();
    s.board.finding = Some(i);
    if let Some(at) = at {
        reveal(s, at);
    }
}
fn checks(ui: &mut Ui, s: &mut AppState) {
    let current = local(|l| l.check.is_current(s.session.project()));
    if !current {
        dock::note(ui, Tone::Busy, "Checking the design rules…");
        return;
    }
    if let Some(e) = local(|l| l.failed.clone()) {
        dock::note(ui, Tone::Error, &format!("The check failed: {e}"));
        if dock::empty(ui, "", Some("Run DRC again")) {
            super::action(s, "drc.run");
        }
        return;
    }
    let assistant = crate::chat::installed(s);
    let mut ask = None;
    let all = &s.board.findings;
    if all.is_empty() {
        dock::note(ui, Tone::Good, "The board follows the design rules.");
        let open = s.board.rats.as_ref().map_or(0, |r| r.len());
        if open > 0 {
            let text = format!(
                "Not routed yet: {}; see Nets.",
                cc_look::text::count(open, "connection")
            );
            dock::note(ui, Tone::Warning, &text);
        }
        return;
    }
    let mut filter = local(|l| std::mem::take(&mut l.left.checks));
    dock::filter(ui, "Filter findings", &mut filter);
    let p = s.session.project();
    let known = local(|l| l.left.found.take())
        .filter(|(q, f, _)| Arc::ptr_eq(q, p) && *f == filter)
        .map(|k| k.2);
    let found = known.unwrap_or_else(|| {
        let hit = |i: &usize| {
            let f = &all[*i];
            filter.is_empty() || matches(&filter, &format!("{} {}", f.code, f.message))
        };
        let mut v: Vec<usize> = (0..all.len()).filter(hit).collect();
        v.sort_by_key(|i| std::cmp::Reverse(all[*i].severity));
        v
    });
    let now = s.board.finding;
    let board = p.board.as_ref();
    let mut hit = None;
    let room = ui.available_height() - if now.is_some() { 150.0 } else { 0.0 };
    ui.allocate_ui(vec2(ui.available_width(), room.max(80.0)), |ui| {
        list(ui, "pcb_checks", found.len(), |ui, k| {
            let (i, t) = (found[k], Tokens::get(ui.ctx()));
            let f = &all[i];
            // The part tells findings with the same text apart; the details below name both items.
            let names = board.map(|b| who(b, f)).unwrap_or_default();
            let mut parts = names.split(", ");
            let one = parts.find(|n| n.contains(|c: char| c.is_ascii_digit()));
            let r = Row {
                label: &f.message,
                end: one.unwrap_or(""),
                icon: Some(match f.severity {
                    Severity::Error => ("error", t.error),
                    Severity::Warning => ("warning", t.warning),
                    Severity::Info => ("info", t.text_dim),
                }),
                selected: now == Some(i),
                ..Default::default()
            };
            if row(ui, &r).0.clicked() {
                hit = Some(i);
            }
        });
    });
    if let Some(f) = now.and_then(|i| all.get(i)) {
        dock::section(ui, severity(f), |ui| {
            ui.add(egui::Label::new(&f.message).wrap());
            forms::info_row(ui, "Check", &f.code);
            let names = board.map(|b| who(b, f)).unwrap_or_default();
            if !names.is_empty() {
                forms::info_row(ui, "Between", &names);
            }
            if let Some(at) = f.at {
                let at = format!("{:.3}, {:.3} mm", at.x.to_mm(), at.y.to_mm());
                forms::info_row(ui, "Position", &at);
            }
            if assistant && forms::push_button(ui, "Ask about this", false) {
                ask = Some(format!("DRC {}: {}. Between: {names}", f.code, f.message));
            }
        });
    }
    local(|l| {
        l.left.found = Some((p.clone(), filter.clone(), found));
        l.left.checks = filter;
    });
    if let Some(i) = hit {
        show_finding(s, i);
    }
    if let Some(finding) = ask {
        crate::chat::ask_about(ui.ctx(), s, &finding);
    }
}
/// The items of a finding by name, such as "R2.1, track".
fn who(b: &Board, f: &Finding) -> String {
    let part = |id: &FootprintId| b.footprints.get(id).map_or("?", |f| f.designator.as_str());
    let name = |i: &Item| match i {
        Item::Pad(id, n) if n.is_empty() => part(id).to_string(),
        Item::Pad(id, n) => format!("{}.{n}", part(id)),
        Item::Footprint(id) => part(id).to_string(),
        Item::Track(_) => "track".into(),
        Item::Via(_) => "via".into(),
        Item::Zone(_) => "zone".into(),
        Item::BoardShape(_) => "drawing".into(),
        _ => String::new(),
    };
    let mut all: Vec<_> = f.subjects.iter().map(name).collect();
    all.retain(|n| !n.is_empty());
    all.dedup();
    all.join(", ")
}
fn severity(f: &Finding) -> &'static str {
    match f.severity {
        Severity::Info => "Note",
        Severity::Warning => "Warning",
        Severity::Error => "Error",
    }
}
