//! What the pointer does with each tool.
use super::geometry::*;
use super::{Drag, Event, State};
use cc_geom::dist;
use cc_model::*;
use egui::{Key, PointerButton};

/// Tools that end with a closed area.
const AREAS: [&str; 5] = ["zone", "keepout", "area", "outline", "stitch"];

fn mm(v: f64) -> String {
    format!("{:.3} mm", v / 1e6)
}
fn select(s: &mut State, item: Option<Item>, out: &mut Vec<Event>) {
    s.selected = item.iter().cloned().collect();
    out.push(Event::Select(item));
}

/// Handles the input of the active tool. Returns how far the selection is being dragged, and the lines of the hint
/// next to the pointer.
pub(super) fn run(
    ui: &egui::Ui,
    resp: &egui::Response,
    b: &Board,
    s: &mut State,
    at: Option<Pt>,
    tol: f64,
    out: &mut Vec<Event>,
) -> (Option<Pt>, Vec<String>) {
    let area = AREAS.contains(&s.tool.as_str());
    let drafts = ["track", "pair", "line", "rect", "circle", "measure"].contains(&s.tool.as_str());
    if !(area || drafts) {
        s.draft.clear();
    }
    if s.tool != "pair" {
        s.nets.clear();
    }
    let typing = ui.ctx().text_edit_focused();
    let key = |k| !typing && ui.input(|i| i.key_pressed(k));
    if key(Key::Escape) {
        s.draft.clear();
    }
    if key(Key::Backspace) {
        s.draft.pop();
    }
    let copper = ["track", "tune", "via"].contains(&s.tool.as_str());
    s.cursor = at.map(|c| match copper_at(b, c, s.active, tol) {
        Some((q, _)) if copper => q,
        _ => s.snap(c),
    });
    let hovering = resp.hovered() && !resp.dragged() && at.is_some();
    s.hover_net = at.filter(|_| hovering).and_then(|c| net_at(b, c, tol, s));
    s.hover = None;

    let click = resp.clicked().then_some(at.zip(s.cursor)).flatten();
    let double = resp.double_clicked();
    let mut by = None;
    let mut hint = Vec::new();
    match s.tool.as_str() {
        "track" => {
            if let Some((raw, to)) = click {
                track(b, s, raw, to, double, tol, out);
            }
            hint = track_hint(b, s);
        }
        "pair" => {
            if let Some((raw, to)) = click {
                pair(b, s, raw, to, double, tol, out);
            }
            hint.push(match s.nets.len() {
                0 => "Click a pad of the first net".into(),
                1 => format!("{}: click a pad of the second net", s.nets[0].0),
                _ if s.draft.is_empty() => "Click where the pair starts".into(),
                _ => format!(
                    "{} / {}   {}",
                    s.nets[0].0,
                    s.nets[1].0,
                    mm(s.track_path().map_or(0.0, |v| path_length(&v)))
                ),
            });
        }
        "tune" => {
            if let Some((raw, _)) = click
                && let Some(n) = net_at(b, raw, tol, s)
            {
                select(s, Some(Item::Net(n)), out);
            }
            hint.push("Click a track or pad of the net".into());
        }
        "via" => {
            if let Some((_, to)) = click {
                out.push(Event::Via(to));
            }
            hint.push("Click to place a via".into());
            hint.extend(s.hover_net.iter().map(|n| n.0.clone()));
        }
        "text" | "hole" => {
            if let Some((_, to)) = click {
                out.push(Event::Click(to));
            }
            hint.push(format!("Click to place the {}", s.tool));
        }
        "line" | "rect" | "circle" => {
            if let Some((_, to)) = click {
                shape(s, to, double, out);
            }
            hint = shape_hint(s);
        }
        "measure" => {
            if let Some((_, to)) = click {
                if s.draft.len() > 1 {
                    s.draft.clear();
                }
                s.draft.push(to);
            }
            hint = measure_hint(b, s);
        }
        _ if area => {
            let first = s.draft.first().copied();
            let mut close = key(Key::Enter) || double;
            if let Some((raw, to)) = click {
                let back = first.is_some_and(|f| s.draft.len() > 2 && dist(raw, f) <= tol * 2.0);
                if back {
                    close = true;
                } else if s.draft.last() != Some(&to) {
                    s.draft.push(to);
                }
            }
            if close && s.draft.len() > 2 {
                out.push(Event::Area(std::mem::take(&mut s.draft)));
            }
            hint = area_hint(s);
        }
        _ => {
            by = pick(ui, resp, b, s, at, tol, out);
            if hovering {
                s.hover = at.and_then(|c| hit(b, c, tol, s));
            }
            if let Some(by) = by {
                hint.push(format!(
                    "dx {}  dy {}",
                    mm(by.x.0 as f64),
                    mm(by.y.0 as f64)
                ));
            }
        }
    }
    (by, hint)
}

/// Clicks, drags and the rubber band. Returns the present offset of a drag.
fn pick(
    ui: &egui::Ui,
    resp: &egui::Response,
    b: &Board,
    s: &mut State,
    at: Option<Pt>,
    tol: f64,
    out: &mut Vec<Event>,
) -> Option<Pt> {
    let shift = ui.input(|i| i.modifiers.shift);
    if resp.drag_started_by(PointerButton::Primary)
        && let Some(q) = ui.input(|i| i.pointer.press_origin())
    {
        let from = s.view.to_world(resp.rect, q);
        let under = hit(b, from, tol, s).filter(|_| !shift);
        let held = under.as_ref().is_some_and(|i| s.selected.contains(i));
        if let Some(i) =
            under.filter(|i| (held || matches!(i, Item::Footprint(_))) && movable(b, i))
        {
            if !held {
                select(s, Some(i.clone()), out);
            }
            let anchor = locate(b, &i).unwrap_or(from);
            s.drag = Some(Drag::Move { from, anchor });
        } else {
            s.drag = Some(Drag::Band {
                from: q,
                keep: shift,
            });
        }
    }
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        s.drag = None;
    }
    let mut by = None;
    if let (Some(Drag::Move { from, anchor }), Some(c)) = (s.drag, at) {
        by = Some(s.snap(anchor + c - from) - anchor);
    }
    if resp.drag_stopped_by(PointerButton::Primary) {
        match s.drag.take() {
            Some(Drag::Move { .. }) => {
                let items: Vec<_> = (s.selected.iter())
                    .filter(|i| movable(b, i))
                    .cloned()
                    .collect();
                if let Some(by) = by.filter(|v| *v != Pt::default()) {
                    let part = match items.as_slice() {
                        [Item::Footprint(id)] => b.footprints.get(id).map(|f| (*id, f.at + by)),
                        _ => None,
                    };
                    out.push(match part {
                        Some((footprint, to)) => Event::Moved { footprint, to },
                        None => Event::MovedItems { items, by },
                    });
                }
                // The board shows the new place from the next frame on.
                return None;
            }
            Some(Drag::Band { from, keep }) => {
                if let Some(q) = resp.interact_pointer_pos() {
                    let (v, w) = (
                        s.view.to_world(resp.rect, from.min(q)),
                        s.view.to_world(resp.rect, from.max(q)),
                    );
                    let mut found = items_in(b, s, Some((v, w)), q.x < from.x);
                    if keep {
                        found.retain(|i| !s.selected.contains(i));
                        s.selected.append(&mut found);
                    } else {
                        s.selected = found;
                    }
                }
            }
            None => {}
        }
    }
    let Some(c) = at else { return by };
    if resp.clicked() {
        let item = hit(b, c, tol, s);
        match item {
            Some(i) if shift => match s.selected.iter().position(|x| *x == i) {
                Some(n) => drop(s.selected.remove(n)),
                None => s.selected.push(i),
            },
            None if shift => {}
            i => select(s, i, out),
        }
    }
    // The menu is about what is under the pointer, unless that is already selected.
    if resp.secondary_clicked()
        && let Some(i) = hit(b, c, tol, s).filter(|i| !s.selected.contains(i))
    {
        select(s, Some(i), out);
    }
    by.filter(|_| s.drag.is_some())
}

fn track(b: &Board, s: &mut State, raw: Pt, to: Pt, double: bool, tol: f64, out: &mut Vec<Event>) {
    let Some((&first, &last)) = s.draft.first().zip(s.draft.last()) else {
        if !double {
            s.draft.push(to);
        }
        return;
    };
    let net = s.track_net(b);
    let mut done = double;
    if !done {
        if let Some((_, other)) = copper_at(b, raw, s.active, tol) {
            // No corner on another net's copper: it would short the nets.
            if net.is_some() && other.is_some() && net != other {
                return;
            }
            done = net.is_some() && net == other && to != first;
        }
        s.draft.extend(path45(last, to).into_iter().skip(1));
    }
    if done && s.draft.len() > 1 {
        out.push(Event::TrackDone {
            layer: s.active,
            net,
            path: std::mem::take(&mut s.draft),
        });
    }
}
fn track_hint(b: &Board, s: &State) -> Vec<String> {
    let Some(path) = s.track_path().filter(|_| !s.draft.is_empty()) else {
        return vec!["Click a pad or track to start".into()];
    };
    let net = s.track_net(b);
    let name = net.as_ref().map_or("No net", |n| n.0.as_str());
    let width = if s.width.0 > 0 {
        format!("   {} mm", s.width.to_mm())
    } else {
        String::new()
    };
    let mut length = mm(path_length(&path));
    if let Some((_, _, left)) = target(s) {
        length += &format!("   {} left", mm(left));
    }
    vec![
        format!("{name}{width}"),
        length,
        "Tab: width and layer   V: via   Backspace: back".into(),
    ]
}
/// The nearest open end of the net being routed: from the pointer, to the end, and the distance.
pub(super) fn target(s: &State) -> Option<(Pt, Pt, f64)> {
    let (first, to) = (s.draft.first()?, s.cursor?);
    let rats = s.rats.as_ref()?;
    // The far ends of the lines that start where the track does.
    let ends = rats.iter().filter_map(|(_, a, z)| match () {
        () if a == first => Some(*z),
        () if z == first => Some(*a),
        () => None,
    });
    ends.map(|q| (to, q, dist(to, q)))
        .min_by(|a, b| a.2.total_cmp(&b.2))
}

/// Two clicks on copper pick the nets, further clicks draw the centre line, a double click ends it.
fn pair(b: &Board, s: &mut State, raw: Pt, to: Pt, double: bool, tol: f64, out: &mut Vec<Event>) {
    let [a, z] = s.nets.as_slice() else {
        if let Some((_, Some(n))) = copper_at(b, raw, s.active, tol)
            && !s.nets.contains(&n)
        {
            s.nets.push(n);
        }
        return;
    };
    let (a, z) = (a.clone(), z.clone());
    match s.draft.last() {
        Some(&last) => s.draft.extend(path45(last, to).into_iter().skip(1)),
        None if !double => s.draft.push(to),
        None => {}
    }
    if double && s.draft.len() > 1 {
        out.push(Event::PairDone {
            a,
            b: z,
            layer: s.active,
            path: std::mem::take(&mut s.draft),
        });
    }
}

/// The drawing from the first point to `to`; `None` while both are the same.
pub(super) fn shape_of(tool: &str, a: Pt, to: Pt) -> Option<DrawingKind> {
    if a == to {
        return None;
    }
    Some(match tool {
        "line" => DrawingKind::Seg(Seg::Line { a, b: to }),
        "circle" => DrawingKind::Circle {
            c: a,
            r: Nm(dist(a, to).round() as i64),
        },
        _ if a.x == to.x || a.y == to.y => return None,
        _ => DrawingKind::Poly(Poly {
            outer: vec![a, Pt { x: to.x, y: a.y }, to, Pt { x: a.x, y: to.y }],
            holes: Vec::new(),
        }),
    })
}
/// A line goes on from its end until a double click or Esc.
fn shape(s: &mut State, to: Pt, double: bool, out: &mut Vec<Event>) {
    let Some(&a) = s.draft.first() else {
        if !double {
            s.draft.push(to);
        }
        return;
    };
    if let Some(k) = shape_of(&s.tool, a, to) {
        out.push(Event::Shape(k));
        s.draft.clear();
        if s.tool == "line" {
            s.draft.push(to);
        }
    }
    if double {
        s.draft.clear();
    }
}
fn shape_hint(s: &State) -> Vec<String> {
    let Some((a, to)) = s.draft.first().zip(s.cursor.as_ref()) else {
        return vec![match s.tool.as_str() {
            "circle" => "Click the centre".into(),
            _ => "Click the first point".into(),
        }];
    };
    let d = *to - *a;
    vec![match s.tool.as_str() {
        "rect" => format!("{} x {}", mm(d.x.0.abs() as f64), mm(d.y.0.abs() as f64)),
        "circle" => format!("Radius {}", mm(dist(*a, *to))),
        _ => mm(dist(*a, *to)),
    }]
}
fn measure_hint(b: &Board, s: &State) -> Vec<String> {
    let Some(&a) = s.draft.first() else {
        return vec!["Click the first point".into()];
    };
    let Some(z) = s.draft.get(1).copied().or(s.cursor) else {
        return Vec::new();
    };
    let d = z - a;
    let mut out = vec![
        format!("Distance {}", mm(dist(a, z))),
        format!(
            "dx {}   dy {}",
            mm(d.x.0.abs() as f64),
            mm(d.y.0.abs() as f64)
        ),
    ];
    out.extend(gap(b, a, z, s).map(|g| format!("Copper to copper {}", mm(g))));
    out
}
fn area_hint(s: &State) -> Vec<String> {
    let what = match s.tool.as_str() {
        "outline" => "board outline",
        "keepout" => "keepout",
        "stitch" => "area to stitch",
        "area" => "rule area",
        _ => "zone",
    };
    let Some((last, to)) = s.draft.last().zip(s.cursor) else {
        return vec![format!("Click the first corner of the {what}")];
    };
    let d = to - *last;
    let end = if s.draft.len() > 2 {
        "Enter or click the first corner to close"
    } else {
        "Click the next corner"
    };
    vec![
        format!("dx {}   dy {}", mm(d.x.0 as f64), mm(d.y.0 as f64)),
        end.into(),
    ]
}
