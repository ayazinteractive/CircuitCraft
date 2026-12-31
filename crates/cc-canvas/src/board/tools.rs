//! What the pointer does with each tool.
use super::edge::arc_on;
use super::geometry::*;
use super::slide::{slide_pair, slide_via};
use super::{Drag, Event, State};
use crate::net_label;
use cc_geom::dist;
use cc_model::*;
use egui::{Key, PointerButton};

/// Tools that end with a closed area.
const AREAS: [&str; 6] = ["zone", "keepout", "area", "outline", "cutout", "stitch"];
/// Those that may have arcs.
const EDGES: [&str; 2] = ["outline", "cutout"];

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
    let drafts = [
        "track",
        "pair",
        "line",
        "rect",
        "circle",
        "measure",
        "dimension",
    ]
    .contains(&s.tool.as_str());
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
        s.bends.remove(&(s.draft.len().max(1) - 1));
        s.draft.pop();
    }
    if s.draft.is_empty() {
        s.bends.clear();
    }
    let click = resp.clicked() && at.is_some();
    match s.tool.as_str() {
        "track" | "pair" if key(Key::Space) => s.straight = !s.straight,
        t if EDGES.contains(&t) && key(Key::A) => s.arc = !s.arc,
        "track" if click && s.draft.is_empty() => reach_layer(b, s, at, tol),
        _ => {}
    }
    s.cursor = at.map(|c| snapped(b, s, c, tol));
    let hovering = resp.hovered() && !resp.dragged() && at.is_some();
    s.hover_net = at.filter(|_| hovering).and_then(|c| net_at(b, c, tol, s));
    s.hover = None;

    let click = click.then_some(at.zip(s.cursor)).flatten();
    let double = resp.double_clicked();
    let mut by = None;
    let mut hint = Vec::new();
    s.guides.clear();
    match s.tool.as_str() {
        "place" => {
            let part = s.selected.first().and_then(|i| locate(b, i));
            if let Some((from, to)) = part.zip(at) {
                let raw = to - from;
                let off = in_line(b, s, raw, s.snap(to) - from);
                by = Some(off);
                s.cursor = Some(from + off);
                if resp.clicked() {
                    out.push(Event::Click(from + off));
                }
            }
            let name = s.selected.first().and_then(|i| match i {
                Item::Footprint(id) => Some(b.footprints.get(id)?.designator.as_str()),
                _ => None,
            });
            hint.push(format!("Click to place {}", name.unwrap_or("the part")));
            hint.push("R: rotate   F: flip   Esc: stop".into());
            hint.extend(trouble(b, s));
        }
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
                1 => format!("{}: click a pad of the second net", net_label(&s.nets[0])),
                _ if s.draft.is_empty() => "Click where the pair starts".into(),
                _ => format!(
                    "{} / {}   {}",
                    net_label(&s.nets[0]),
                    net_label(&s.nets[1]),
                    mm(s.track_path().map_or(0.0, |v| path_length(&v)))
                ),
            });
            hint.extend(s.blocked.clone());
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
            hint.extend(s.hover_net.iter().map(|n| net_label(n).to_owned()));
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
        "dimension" => {
            if let Some((_, to)) = click
                && s.draft.last() != Some(&to)
            {
                s.draft.push(to);
                if s.draft.len() > s.ends() {
                    out.push(Event::Dimension(std::mem::take(&mut s.draft)));
                }
            }
            hint.push(match s.draft.len() {
                n if n == s.ends() => "Click where the figure goes".into(),
                0 if s.round => "Click the hole, circle or arc".into(),
                0 => "Click the first end".into(),
                _ => "Click the other end".into(),
            });
        }
        _ if area => {
            let first = s.draft.first().copied();
            let bends = !s.bends.is_empty() || s.arc && EDGES.contains(&s.tool.as_str());
            let enough = |s: &State| s.draft.len() > if bends { 1 } else { 2 };
            let mut close = key(Key::Enter) || double;
            let mut arc = false;
            if let Some((raw, to)) = click {
                let back = first.is_some_and(|f| enough(s) && dist(raw, f) <= tol * 2.0);
                if back {
                    (close, arc) = (true, s.arc);
                } else if s.draft.last() != Some(&to) {
                    let mid = match s.edge(Some(to)).pop() {
                        Some(Seg::Arc { mid, .. }) => Some(mid),
                        _ => None,
                    };
                    s.bends.extend(mid.map(|m| (s.draft.len(), m)));
                    s.draft.push(to);
                }
            }
            if close && enough(s) {
                let was = std::mem::replace(&mut s.arc, arc);
                let edge = s.edge(first);
                s.arc = was;
                let ring = std::mem::take(&mut s.draft);
                s.bends.clear();
                out.push(if EDGES.contains(&s.tool.as_str()) {
                    Event::Edge(edge)
                } else {
                    Event::Area(ring)
                });
            }
            hint = area_hint(s);
        }
        _ => {
            by = pick(ui, resp, b, s, at, tol, out);
            if hovering {
                s.hover = at.and_then(|c| hit(b, c, tol, s));
            }
            hint = drag_hint(b, s, by);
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
        let alone = !held || s.selected.len() == 1;
        // These are dragged at once, the others only when they are selected already.
        let direct = |i: &Item| !matches!(i, Item::Zone(_));
        s.drag = Some(match under.filter(|i| held || direct(i)) {
            Some(i) => {
                if !held {
                    select(s, Some(i.clone()), out);
                }
                let anchor = locate(b, &i).unwrap_or(from);
                match i {
                    _ if !movable(b, &i) => Drag::Locked,
                    Item::Track(_) | Item::Via(_) if alone => Drag::Slide {
                        from,
                        anchor,
                        item: i,
                    },
                    _ => Drag::Move { from, anchor },
                }
            }
            None => Drag::Band {
                from: q,
                keep: shift,
            },
        });
    }
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        s.drag = None;
    }
    let mut by = None;
    s.slide = None;
    match (&s.drag, at) {
        (Some(Drag::Move { from, anchor }), Some(c)) => {
            by = Some((c - *from, s.snap(*anchor + c - *from) - *anchor));
        }
        (Some(Drag::Slide { from, anchor, item }), Some(c)) => {
            let by = s.snap(*anchor + c - *from) - *anchor;
            s.slide = match item {
                _ if by == Pt::default() => None,
                Item::Track(id) => slide_pair(b, *id, *from, by, &s.pairs),
                Item::Via(id) => slide_via(b, *id, by),
                _ => None,
            };
        }
        _ => {}
    }
    let by = by.map(|(raw, by)| in_line(b, s, raw, by));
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
                return by;
            }
            Some(Drag::Slide { .. }) => {
                out.extend(s.slide.clone().map(Event::Slide));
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
            Some(Drag::Locked) | None => {}
        }
    }
    let Some(c) = at else { return by };
    // Cmd+click shows the whole net, and everything else steps back.
    if resp.clicked()
        && ui.input(|i| i.modifiers.command)
        && let Some(n) = net_at(b, c, tol, s)
    {
        select(s, Some(Item::Net(n)), out);
    } else if resp.clicked() {
        let item = hit(b, c, tol, s).or_else(|| zone_at(b, c, s));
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
        && let Some(i) = hit(b, c, tol, s)
            .or_else(|| zone_at(b, c, s))
            .filter(|i| !s.selected.contains(i))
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
        // No corner on another net's copper: it would short the nets.
        if let (Some(n), Some((_, Some(other)))) = (&net, copper_at(b, raw, s.active, tol))
            && *n != other
        {
            let text = format!(
                "That copper is on net {}, this track on {}",
                net_label(&other),
                net_label(n)
            );
            out.push(Event::Refused(text));
            return;
        }
        let there = touch_at(b, raw, s.active, tol, to).and_then(|c| c.1);
        // It looks like the end, but it is on the other side of the board.
        let mut others = b.layers.iter().filter(|l| l.kind == LayerKind::Copper);
        let goal = |l: &&Layer| copper_at(b, raw, l.id, 0.0).is_some_and(|c| c.1 == net);
        if net.is_some()
            && there.is_none()
            && let Some(l) = others.find(goal)
        {
            let text = format!(
                "That copper is on {}. Press V to go there with a via",
                l.name
            );
            out.push(Event::Refused(text));
            return;
        }
        done = net.is_some() && net == there && to != first;
        s.draft
            .extend(path45(last, to, s.straight).into_iter().skip(1));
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
    let name = net.as_ref().map_or("No net", net_label);
    let width = if s.width.0 > 0 {
        format!("   {} mm", s.width.to_mm())
    } else {
        String::new()
    };
    let mut length = mm(path_length(&path));
    if let Some((_, _, left)) = target(s) {
        length += &format!("   {} left", mm(left));
    }
    let mut out = vec![format!("{name}{width}"), length];
    if let Some(why) = &s.blocked {
        out.insert(1, why.clone());
    }
    out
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
/// Where the pointer counts: on copper for the tools that need it, else on the grid.
fn snapped(b: &Board, s: &State, c: Pt, tol: f64) -> Pt {
    let grid = s.snap(c);
    let on = match s.tool.as_str() {
        "track" => {
            let own = s.track_net(b);
            touch_at(b, c, s.active, tol, grid).filter(|q| own.is_none() || q.1 == own)
        }
        "tune" | "via" => touch_at(b, c, s.active, tol, grid),
        "measure" => copper_at(b, c, s.active, 0.0),
        "dimension" if s.draft.len() >= s.ends() => None,
        "dimension" if s.round => Some((c, None)),
        "dimension" => spot_near(b, c, tol * 1.6).map(|q| (q, None)),
        _ => None,
    };
    on.map_or(grid, |q| q.0)
}
/// A track that starts on copper of another layer than the active one makes that layer active.
fn reach_layer(b: &Board, s: &mut State, at: Option<Pt>, tol: f64) {
    let Some(c) = at else { return };
    let on = |l: LayerId| touch_at(b, c, l, tol, c).is_some();
    if on(s.active) {
        return;
    }
    let mut layers = b.layers.iter().filter(|l| l.kind == LayerKind::Copper);
    if let Some(l) = layers.find(|l| s.shows(l.id) && on(l.id)) {
        s.active = l.id;
    }
}
/// Why the parts being moved should not stay there.
fn trouble(b: &Board, s: &State) -> Vec<String> {
    let names: Vec<_> = (s.overlaps.iter())
        .filter(|id| !s.selected.contains(&Item::Footprint(**id)))
        .filter_map(|id| Some(b.footprints.get(id)?.designator.as_str()))
        .take(3)
        .collect();
    let mut out = Vec::new();
    if !names.is_empty() {
        out.push(format!("Lies on {}", names.join(", ")));
    }
    out.extend(s.clashes.first().map(|f| f.message.clone()));
    out
}
/// Puts the moved parts in line with a neighbour that is less than half a grid step away, and shows that line.
fn in_line(b: &Board, s: &mut State, raw: Pt, by: Pt) -> Pt {
    let own = |id: &FootprintId| s.selected.contains(&Item::Footprint(*id));
    let picked = b.footprints.iter().filter(|x| own(x.0));
    let boxes = picked.map(|x| fp_bounds(x.1));
    let Some(me) = bounds(boxes.flat_map(|r| [r.0, r.1])) else {
        return by;
    };
    let most = if s.grid.0 > 0 { s.grid.0 } else { super::GRID } / 2;
    let others: Vec<_> = (b.footprints.iter())
        .filter(|x| !own(x.0) && !x.1.footprint.pads.is_empty())
        .map(|x| fp_bounds(x.1))
        .collect();
    let mut out = by;
    let mut lines = Vec::new();
    for flat in [true, false] {
        // Along the axis, and across it.
        let u = |p: Pt| if flat { p.x.0 } else { p.y.0 };
        let v = |p: Pt| if flat { p.y.0 } else { p.x.0 };
        let marks = |r: (Pt, Pt)| [u(r.0), (u(r.0) + u(r.1)) / 2, u(r.1)];
        let mut best: Option<(i64, i64, i64, (Pt, Pt))> = None;
        for o in &others {
            // The nearest neighbour counts, up to 20 mm away.
            let (lo, hi) = (v(me.0) + v(raw), v(me.1) + v(raw));
            let far = (v(o.0) - hi).max(lo - v(o.1)).max(0);
            if far > 20_000_000 {
                continue;
            }
            for (mine, theirs) in marks(me).into_iter().zip(marks(*o)) {
                let to = theirs - mine;
                if (to - u(raw)).abs() <= most && best.is_none_or(|b| far < b.0) {
                    best = Some((far, to, theirs, *o));
                }
            }
        }
        if let Some((_, to, at, o)) = best {
            if flat {
                out.x = Nm(to);
            } else {
                out.y = Nm(to);
            }
            lines.push((flat, at, o));
        }
    }
    for (flat, at, o) in lines {
        let v = |p: Pt| if flat { p.y.0 } else { p.x.0 };
        let (lo, hi) = (v(me.0 + out).min(v(o.0)), v(me.1 + out).max(v(o.1)));
        let point = |c: i64| if flat { Pt::new(at, c) } else { Pt::new(c, at) };
        s.guides.push((point(lo - 500_000), point(hi + 500_000)));
    }
    out
}
fn drag_hint(b: &Board, s: &State, by: Option<Pt>) -> Vec<String> {
    let move_by = |by: Pt| format!("dx {}  dy {}", mm(by.x.0 as f64), mm(by.y.0 as f64));
    match (&s.drag, by, &s.slide) {
        (Some(Drag::Locked), ..) => {
            vec!["Locked. Right click to unlock it.".into()]
        }
        (_, Some(by), _) => {
            let mut out = vec![move_by(by)];
            if let [i @ Item::Footprint(_)] = s.selected.as_slice()
                && let Some(q) = locate(b, i).map(|q| q + by)
            {
                out.push(format!(
                    "at {:.2}, {:.2}   R: rotate   F: flip",
                    q.x.to_mm(),
                    q.y.to_mm()
                ));
            }
            out.extend(trouble(b, s));
            out
        }
        (.., Some(q)) => match q.via {
            Some((_, by)) => vec![move_by(by)],
            None => q.main.map(|(a, b)| mm(dist(a, b))).into_iter().collect(),
        },
        _ => Vec::new(),
    }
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
        Some(&last) => s
            .draft
            .extend(path45(last, to, s.straight).into_iter().skip(1)),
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
            "circle" => "Click the center".into(),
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
        "cutout" => "cut-out",
        "keepout" => "keepout",
        "stitch" => "area to stitch",
        "area" => "rule area",
        _ => "zone",
    };
    let edge = EDGES.contains(&s.tool.as_str());
    let Some((last, to)) = s.draft.last().zip(s.cursor) else {
        return vec![format!("Click the first corner of the {what}")];
    };
    let d = to - *last;
    let end = if s.draft.len() > 2 {
        "Enter or click the first corner to close"
    } else {
        "Click the next corner"
    };
    let mut out = vec![
        format!("dx {}   dy {}", mm(d.x.0 as f64), mm(d.y.0 as f64)),
        end.into(),
    ];
    if edge {
        let what = if s.arc { "straight line" } else { "arc" };
        out.push(format!("A: {what}"));
    }
    out
}

impl State {
    /// How many places a dimension measures.
    pub fn ends(&self) -> usize {
        if self.round { 1 } else { 2 }
    }
    /// Takes up a board edge again that could not be used, without its closing segment.
    pub fn resume(&mut self, path: &[Seg]) {
        self.draft.clear();
        self.bends.clear();
        for (i, s) in path.iter().enumerate() {
            let (Seg::Line { a, .. } | Seg::Arc { a, .. }) = *s;
            self.draft.push(a);
            if let Seg::Arc { mid, .. } = s
                && i + 1 < path.len()
            {
                self.bends.insert(i + 1, *mid);
            }
        }
    }
    /// The board edge being drawn as segments, on to `to`.
    pub(super) fn edge(&self, to: Option<Pt>) -> Vec<Seg> {
        let mut out: Vec<Seg> = Vec::new();
        for i in 1..self.draft.len() {
            let (a, b) = (self.draft[i - 1], self.draft[i]);
            out.push(match self.bends.get(&i) {
                Some(mid) => Seg::Arc { a, mid: *mid, b },
                None => Seg::Line { a, b },
            });
        }
        if let Some((from, to)) = self.draft.last().copied().zip(to).filter(|(a, b)| a != b) {
            let seg = if self.arc && EDGES.contains(&self.tool.as_str()) {
                arc_on(out.last(), from, to)
            } else {
                Seg::Line { a: from, b: to }
            };
            out.push(seg);
        }
        out
    }
}
