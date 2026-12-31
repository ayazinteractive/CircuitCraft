use crate::View;
use cc_geom::{dist, dist_pt_seg, place, strictly_inside};
use cc_look::{EdaTokens, Tokens};
use cc_model::*;
use egui::{Align2, Color32, FontId, Key, PointerButton, Pos2, Rect, Sense, Shape, Stroke, pos2};
use std::collections::BTreeMap;

const GRID: i64 = 1_270_000;

#[derive(Clone, Debug, Default)]
pub struct State {
    pub view: View,
    pub selected: Vec<Item>,
    /// Active tool: "select" "wire" "place"
    pub tool: String,
    /// The wire being drawn
    pub draft: Vec<Pt>,
    /// The part to place
    pub ghost: Option<PartId>,
    pub ghost_rot: Angle,
    pub fitted: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Select(Option<Item>),
    Moved { symbol: SymbolId, to: Pt },
    WireDone(Vec<Pt>),
    Place { part: PartId, at: Pt, rot: Angle },
}
fn snap(p: Pt) -> Pt {
    let r = |v: i64| (v as f64 / GRID as f64).round() as i64 * GRID;
    Pt::new(r(p.x.0), r(p.y.0))
}
fn pins<'a>(p: &'a Project, sheet: &'a Sheet) -> impl Iterator<Item = Pt> + 'a {
    sheet.symbols.values().flat_map(move |s| {
        let part = p.parts.get(&s.part);
        part.into_iter()
            .flat_map(|q| &q.pins)
            .map(move |n| place(n.at, s.at, s.rot, s.mirror))
    })
}
/// A nearby pin first, then a nearby horizontal/vertical wire, otherwise the grid.
fn snap_connect(p: &Project, sheet: &Sheet, at: Pt, tol: f64) -> Pt {
    let near = pins(p, sheet)
        .filter(|q| dist(*q, at) <= tol)
        .min_by(|a, b| dist(*a, at).total_cmp(&dist(*b, at)));
    if let Some(q) = near {
        return q;
    }
    let mut g = snap(at);
    for s in sheet.wires.values().flat_map(|w| w.path.windows(2)) {
        let (a, b) = (s[0], s[1]);
        if dist_pt_seg(at, a, b) <= tol {
            if a.x == b.x {
                g = Pt {
                    x: a.x,
                    y: g.y.clamp(a.y.min(b.y), a.y.max(b.y)),
                };
                break;
            } else if a.y == b.y {
                g = Pt {
                    x: g.x.clamp(a.x.min(b.x), a.x.max(b.x)),
                    y: a.y,
                };
                break;
            }
        }
    }
    g
}
fn connects(p: &Project, sheet: &Sheet, at: Pt) -> bool {
    pins(p, sheet).any(|q| q == at)
        || sheet.wires.values().any(|w| {
            w.path.contains(&at) || w.path.windows(2).any(|s| strictly_inside(at, s[0], s[1]))
        })
}
fn push_l(path: &mut Vec<Pt>, to: Pt) {
    if let Some(&a) = path.last() {
        let corner = Pt { x: to.x, y: a.y };
        if corner != a && corner != to {
            path.push(corner);
        }
    }
    if path.last() != Some(&to) {
        path.push(to);
    }
}
fn part_points(part: &Part) -> Vec<Pt> {
    let mut v: Vec<Pt> = part.pins.iter().map(|n| n.at).collect();
    for d in &part.drawings {
        match &d.kind {
            DrawingKind::Seg(Seg::Line { a, b }) => v.extend([*a, *b]),
            DrawingKind::Seg(Seg::Arc { a, mid, b }) => v.extend([*a, *mid, *b]),
            DrawingKind::Circle { c, r } => {
                v.extend([*c - Pt { x: *r, y: *r }, *c + Pt { x: *r, y: *r }]);
            }
            DrawingKind::Poly(q) => v.extend(&q.outer),
            DrawingKind::Text { at, .. } => v.push(*at),
        }
    }
    v
}
fn bounds(v: impl IntoIterator<Item = Pt>) -> Option<(Pt, Pt)> {
    v.into_iter().fold(None, |r, p| {
        let (a, b) = r.unwrap_or((p, p));
        Some((
            Pt {
                x: a.x.min(p.x),
                y: a.y.min(p.y),
            },
            Pt {
                x: b.x.max(p.x),
                y: b.y.max(p.y),
            },
        ))
    })
}
fn symbol_box(p: &Project, s: &Symbol) -> (Pt, Pt) {
    let v = p.parts.get(&s.part).map(part_points).unwrap_or_default();
    bounds(v.into_iter().map(|q| place(q, s.at, s.rot, s.mirror))).unwrap_or((s.at, s.at))
}
/// The smallest symbol box, otherwise the nearest wire.
fn hit(p: &Project, id: SheetId, at: Pt, tol: f64) -> Option<Item> {
    let sheet = p.sheets.get(&id)?;
    let t = tol as i64;
    let sym = sheet
        .symbols
        .iter()
        .filter_map(|(k, s)| {
            let (a, b) = symbol_box(p, s);
            let inside = at.x.0 >= a.x.0 - t
                && at.x.0 <= b.x.0 + t
                && at.y.0 >= a.y.0 - t
                && at.y.0 <= b.y.0 + t;
            inside.then_some((dist(a, b), *k))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, k)) = sym {
        return Some(Item::Symbol(id, k));
    }
    sheet
        .wires
        .iter()
        .flat_map(|(k, w)| {
            w.path
                .windows(2)
                .map(move |s| (dist_pt_seg(at, s[0], s[1]), *k))
        })
        .filter(|(d, _)| *d <= tol)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, k)| Item::Wire(id, k))
}
/// Points where three or more ends meet, plus junctions placed by hand.
// shortcut: scans ends x wires every frame, needs a cache for sheets with thousands of wires
fn dots(p: &Project, sheet: &Sheet) -> Vec<Pt> {
    let mut n: BTreeMap<Pt, usize> = BTreeMap::new();
    for q in pins(p, sheet) {
        *n.entry(q).or_default() += 1;
    }
    for w in sheet.wires.values() {
        for (i, q) in w.path.iter().enumerate() {
            *n.entry(*q).or_default() += if i == 0 || i + 1 == w.path.len() {
                1
            } else {
                2
            };
        }
    }
    for (q, c) in &mut n {
        for s in sheet.wires.values().flat_map(|w| w.path.windows(2)) {
            if strictly_inside(*q, s[0], s[1]) {
                *c += 2;
            }
        }
    }
    let mut v: Vec<Pt> = n
        .into_iter()
        .filter(|(_, c)| *c >= 3)
        .map(|(q, _)| q)
        .collect();
    v.extend(&sheet.junctions);
    v
}
/// Arc through three points; a straight line if they are collinear.
fn arc(a: Pos2, m: Pos2, b: Pos2) -> Vec<Pos2> {
    let (u, v) = (m - a, b - a);
    let d = 2.0 * (u.x * v.y - u.y * v.x);
    if d.abs() < 1e-3 {
        return vec![a, m, b];
    }
    let (uu, vv) = (u.length_sq(), v.length_sq());
    let o = egui::vec2((v.y * uu - u.y * vv) / d, (u.x * vv - v.x * uu) / d);
    let (c, r) = (a + o, o.length());
    let tau = std::f32::consts::TAU;
    let (s, am, ab) = ((a - c).angle(), (m - c).angle(), (b - c).angle());
    let (sm, sb) = ((am - s).rem_euclid(tau), (ab - s).rem_euclid(tau));
    let sweep = if sm <= sb { sb } else { sb - tau };
    (0..=24)
        .map(|i| c + r * egui::Vec2::angled(s + sweep * i as f32 / 24.0))
        .collect()
}
struct Pen<'a> {
    painter: &'a egui::Painter,
    view: View,
    rect: Rect,
    eda: EdaTokens,
}
impl Pen<'_> {
    fn at(&self, p: Pt) -> Pos2 {
        self.view.to_screen(self.rect, p)
    }
    fn px(&self, nm: i64) -> f32 {
        (nm as f64 * self.view.scale) as f32
    }
    fn path(&self, path: &[Pt], stroke: Stroke) {
        self.painter
            .line(path.iter().map(|q| self.at(*q)).collect(), stroke);
    }
    /// Text is always horizontal, so it stays readable when the symbol is rotated.
    fn text(&self, at: Pos2, anchor: Align2, text: &str, nm: i64, color: Color32) {
        let size = self.px(nm);
        if size >= 5.0 {
            self.painter.text(
                at,
                anchor,
                text,
                FontId::proportional(size.min(48.0)),
                color,
            );
        }
    }
    fn symbol(&self, part: &Part, at: Pt, rot: Angle, mirror: bool, color: Color32) {
        let to = |q: Pt| self.at(place(q, at, rot, mirror));
        for d in &part.drawings {
            let stroke = Stroke::new(self.px(d.width.0).max(1.4), color);
            match &d.kind {
                DrawingKind::Seg(Seg::Line { a, b }) => {
                    self.painter.line_segment([to(*a), to(*b)], stroke);
                }
                DrawingKind::Seg(Seg::Arc { a, mid, b }) => {
                    self.painter.line(arc(to(*a), to(*mid), to(*b)), stroke);
                }
                DrawingKind::Circle { c, r } => {
                    self.painter
                        .circle(to(*c), self.px(r.0), self.eda.symbol_fill, stroke);
                }
                // shortcut: the fill is only right for convex shapes, triangulate when a concave symbol appears
                DrawingKind::Poly(q) => {
                    let v = q.outer.iter().map(|q| to(*q)).collect();
                    self.painter
                        .add(Shape::convex_polygon(v, self.eda.symbol_fill, stroke));
                }
                DrawingKind::Text {
                    at, text, height, ..
                } => {
                    self.text(to(*at), Align2::CENTER_CENTER, text, height.0, color);
                }
            }
        }
        for n in &part.pins {
            self.painter.circle_stroke(
                to(n.at),
                self.px(200_000).max(1.5),
                Stroke::new(1.0, self.eda.pin),
            );
        }
    }
}
fn grid(pen: &Pen, color: Color32) {
    let mut step = GRID;
    while pen.px(step) < 12.0 {
        step *= 5;
    }
    let (a, b) = (
        pen.view.to_world(pen.rect, pen.rect.min),
        pen.view.to_world(pen.rect, pen.rect.max),
    );
    for i in a.x.0.div_euclid(step)..=b.x.0.div_euclid(step) {
        for j in a.y.0.div_euclid(step)..=b.y.0.div_euclid(step) {
            let q = pen.at(Pt::new(i * step, j * step));
            pen.painter.circle_filled(q, 0.8, color);
        }
    }
}
pub fn show(ui: &mut egui::Ui, p: &Project, sheet: SheetId, s: &mut State) -> Vec<Event> {
    let mut out = Vec::new();
    let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    let (tok, eda) = (Tokens::get(ui.ctx()), EdaTokens::get(ui.ctx()));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, tok.canvas);
    let Some(sh) = p.sheets.get(&sheet) else {
        return out;
    };
    if !s.fitted && rect.width() > 1.0 && rect.height() > 1.0 {
        let boxes = sh.symbols.values().map(|y| symbol_box(p, y));
        let all = boxes
            .flat_map(|(a, b)| [a, b])
            .chain(sh.wires.values().flat_map(|w| w.path.iter().copied()));
        let (a, b) = bounds(all).unwrap_or((
            Pt::new(-20 * GRID, -20 * GRID),
            Pt::new(20 * GRID, 20 * GRID),
        ));
        s.view.fit(rect, a, b);
        s.fitted = true;
    }
    s.view.navigate(ui, &resp);
    let tol = 7.0 / s.view.scale;
    let world = |q: Pos2| s.view.to_world(rect, q);
    let hover = resp.hover_pos().map(world);
    let click = resp
        .interact_pointer_pos()
        .filter(|_| resp.clicked())
        .map(world);
    let keys = ui.memory(|m| m.focused().is_none_or(|f| f == resp.id));
    let key = |k| keys && ui.input(|i| i.key_pressed(k));
    if s.tool != "wire" || key(Key::Escape) {
        s.draft.clear();
    }

    let mut moving: Option<(SymbolId, Pt)> = None;
    let mut preview = Vec::new();
    match s.tool.as_str() {
        "wire" => {
            if let Some(c) = click {
                let c = snap_connect(p, sh, c, tol);
                let started = !s.draft.is_empty();
                if resp.double_clicked() {
                    if s.draft.len() >= 2 {
                        out.push(Event::WireDone(std::mem::take(&mut s.draft)));
                    }
                } else {
                    push_l(&mut s.draft, c);
                    if started && s.draft.len() >= 2 && connects(p, sh, c) {
                        out.push(Event::WireDone(std::mem::take(&mut s.draft)));
                    }
                }
            }
            preview.clone_from(&s.draft);
            if let Some(h) = hover.filter(|_| !preview.is_empty()) {
                push_l(&mut preview, snap_connect(p, sh, h, tol));
            }
        }
        "place" => {
            if key(Key::R) {
                s.ghost_rot = Angle((s.ghost_rot.0 + 90_000).rem_euclid(360_000));
            }
            if let (Some(c), Some(part)) = (click, s.ghost) {
                out.push(Event::Place {
                    part,
                    at: snap(c),
                    rot: s.ghost_rot,
                });
            }
        }
        _ => {
            if let Some(c) = click {
                out.push(Event::Select(hit(p, sheet, c, tol)));
            }
            let id = resp.id.with("drag");
            if resp.drag_started_by(PointerButton::Primary) {
                let from = ui.input(|i| i.pointer.press_origin()).map(world);
                let grab = from.and_then(|q| match hit(p, sheet, q, tol) {
                    Some(Item::Symbol(_, k)) => Some((k, q)),
                    _ => None,
                });
                ui.data_mut(|d| d.insert_temp(id, grab));
                if let Some((k, _)) = grab {
                    out.push(Event::Select(Some(Item::Symbol(sheet, k))));
                }
            }
            let grab: Option<(SymbolId, Pt)> = ui.data(|d| d.get_temp(id)).flatten();
            if let (Some((k, from)), Some(q)) = (grab, resp.interact_pointer_pos())
                && let Some(y) = sh.symbols.get(&k)
            {
                let to = snap(y.at + (world(q) - from));
                if resp.dragged_by(PointerButton::Primary) {
                    moving = Some((k, to));
                } else if resp.drag_stopped_by(PointerButton::Primary) && to != y.at {
                    moving = Some((k, to));
                    out.push(Event::Moved { symbol: k, to });
                }
            }
            if !resp.dragged() {
                ui.data_mut(|d| d.remove::<Option<(SymbolId, Pt)>>(id));
            }
        }
    }

    let pen = Pen {
        painter: &painter,
        view: s.view,
        rect,
        eda,
    };
    grid(&pen, tok.grid);
    let wire_w = pen.px(150_000).max(1.5);
    for (k, w) in &sh.wires {
        if s.selected.contains(&Item::Wire(sheet, *k)) {
            pen.path(&w.path, Stroke::new(wire_w + 3.0, eda.selection));
        }
        pen.path(&w.path, Stroke::new(wire_w, eda.wire));
        if let (Some(n), [a, b, ..]) = (&w.net_name, w.path.as_slice()) {
            let mid = pen.at(*a) + (pen.at(*b) - pen.at(*a)) * 0.5;
            pen.text(
                mid - egui::vec2(0.0, 3.0),
                Align2::CENTER_BOTTOM,
                n,
                GRID,
                eda.net_label,
            );
        }
    }
    for q in dots(p, sh) {
        painter.circle_filled(pen.at(q), pen.px(400_000).max(2.5), eda.junction);
    }
    for (k, y) in &sh.symbols {
        let Some(part) = p.parts.get(&y.part) else {
            continue;
        };
        let mut y = y.clone();
        if let Some((_, to)) = moving.filter(|m| m.0 == *k) {
            y.at = to;
        }
        let selected = s.selected.contains(&Item::Symbol(sheet, *k));
        let color = if selected { eda.selection } else { eda.symbol };
        pen.symbol(part, y.at, y.rot, y.mirror, color);
        let (a, b) = symbol_box(p, &y);
        let r = Rect::from_two_pos(pen.at(a), pen.at(b)).expand(4.0);
        if selected {
            painter.rect_stroke(
                r,
                2.0,
                Stroke::new(1.0, eda.selection),
                egui::StrokeKind::Outside,
            );
        }
        // Text goes to the right of a tall symbol, above and below a wide one, so it never covers the pins.
        let tall = r.height() > r.width();
        let (p1, a1, p2, a2) = if tall {
            let q = pos2(r.right() + 2.0, r.center().y);
            (q, Align2::LEFT_BOTTOM, q, Align2::LEFT_TOP)
        } else {
            (
                r.center_top(),
                Align2::CENTER_BOTTOM,
                r.center_bottom(),
                Align2::CENTER_TOP,
            )
        };
        if part.prefix == "#PWR" {
            pen.text(p1, a1, &part.name, GRID, eda.net_label);
        } else if !y.designator.starts_with('#') {
            pen.text(p1, a1, &y.designator, GRID, tok.text);
        }
        if let Some(v) = y.fields.get("value") {
            pen.text(p2, a2, v, GRID, tok.text);
        }
    }
    if preview.len() >= 2 {
        pen.path(&preview, Stroke::new(wire_w, eda.selection));
    }
    if s.tool == "place"
        && let (Some(h), Some(part)) = (hover, s.ghost.and_then(|g| p.parts.get(&g)))
    {
        pen.symbol(
            part,
            snap(h),
            s.ghost_rot,
            false,
            eda.selection.gamma_multiply(0.6),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    const G: i64 = GRID;
    fn sample() -> (Project, SheetId, SymbolId, WireId) {
        let (sid, yid, wid, pid) = (SheetId(1), SymbolId(2), WireId(3), PartId(4));
        let pin = |n: &str, x| Pin {
            number: n.into(),
            name: n.into(),
            at: Pt::new(x, 0),
            dir: Angle(0),
            kind: PinKind::Passive,
        };
        let part = Part {
            pins: vec![pin("1", -2 * G), pin("2", 2 * G)],
            ..Default::default()
        };
        let sym = Symbol {
            part: pid,
            designator: "R1".into(),
            at: Pt::new(0, 0),
            rot: Angle(90_000),
            mirror: false,
            fields: BTreeMap::new(),
            spice_override: None,
        };
        let wire = Wire {
            path: vec![Pt::new(0, 2 * G), Pt::new(10 * G, 2 * G)],
            from: None,
            to: None,
            net_name: None,
        };
        let mut sh = Sheet::default();
        sh.symbols.insert(yid, sym);
        sh.wires.insert(wid, wire);
        let mut p = Project::default();
        p.parts.insert(pid, part);
        p.sheets.insert(sid, sh);
        (p, sid, yid, wid)
    }
    #[test]
    fn hits_rotated_symbol_wire_and_nothing() {
        let (p, s, y, w) = sample();
        let t = G as f64 / 2.0;
        assert_eq!(hit(&p, s, Pt::new(0, -G), t), Some(Item::Symbol(s, y)));
        assert_eq!(
            hit(&p, s, Pt::new(6 * G, 2 * G + 100), t),
            Some(Item::Wire(s, w))
        );
        assert_eq!(hit(&p, s, Pt::new(6 * G, 6 * G), t), None);
    }
    #[test]
    fn snaps_and_connects() {
        let (p, s, ..) = sample();
        let sh = &p.sheets[&s];
        assert_eq!(snap(Pt::new(G * 2 / 3, -G * 2 / 3)), Pt::new(G, -G));
        let near = snap_connect(&p, sh, Pt::new(300, -2 * G + 300), 1000.0);
        assert_eq!(near, Pt::new(0, -2 * G));
        assert!(connects(&p, sh, near));
        assert!(connects(&p, sh, Pt::new(5 * G, 2 * G)));
        assert!(!connects(&p, sh, Pt::new(5 * G, 3 * G)));
    }
    #[test]
    fn l_path_and_dots() {
        let mut path = vec![Pt::new(0, 0)];
        push_l(&mut path, Pt::new(G, G));
        push_l(&mut path, Pt::new(G, G));
        assert_eq!(path, [Pt::new(0, 0), Pt::new(G, 0), Pt::new(G, G)]);
        let (mut p, s, ..) = sample();
        assert!(dots(&p, &p.sheets[&s]).is_empty());
        let t = Pt::new(5 * G, 2 * G);
        let w = Wire {
            path: vec![t, Pt::new(5 * G, 9 * G)],
            from: None,
            to: None,
            net_name: None,
        };
        if let Some(sh) = p.sheets.get_mut(&s) {
            sh.wires.insert(WireId(9), w);
        }
        assert_eq!(dots(&p, &p.sheets[&s]), [t]);
    }

    /// Each step is one frame: the pointer position and the primary button change, if any.
    fn play(p: &Project, id: SheetId, s: &mut State, steps: &[(Pos2, Option<bool>)]) -> Vec<Event> {
        let ctx = egui::Context::default();
        let mut out = Vec::new();
        let idle = [(steps[0].0, None)];
        for (n, (pos, press)) in idle.iter().chain(steps).enumerate() {
            let mut events = vec![egui::Event::PointerMoved(*pos)];
            if let Some(pressed) = *press {
                events.push(egui::Event::PointerButton {
                    pos: *pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                time: Some(n as f64 * 0.05),
                events,
                ..Default::default()
            };
            let mut full = ctx.run_ui(input, |ui| out.extend(show(ui, p, id, s)));
            full.textures_delta.clear();
        }
        out
    }
    #[test]
    fn drag_emits_one_move_and_wire_ends_on_pin() {
        let (p, id, y, _) = sample();
        // 1 grid step = 12.7 px, the world origin is the screen center
        let at = |x: f32, y: f32| pos2(400.0 + x * 12.7, 300.0 + y * 12.7);
        let mut s = State {
            fitted: true,
            ..Default::default()
        };
        let ev = play(
            &p,
            id,
            &mut s,
            &[
                (at(0.0, 0.0), Some(true)),
                (at(2.0, 0.0), None),
                (at(4.0, 1.0), None),
                (at(4.0, 1.0), Some(false)),
            ],
        );
        let moved: Vec<_> = ev
            .iter()
            .filter(|e| matches!(e, Event::Moved { .. }))
            .collect();
        assert_eq!(
            moved,
            [&Event::Moved {
                symbol: y,
                to: Pt::new(4 * G, G)
            }]
        );

        let mut s = State {
            fitted: true,
            tool: "wire".into(),
            ..Default::default()
        };
        let ev = play(
            &p,
            id,
            &mut s,
            &[
                (at(-6.0, -5.0), Some(true)),
                (at(-6.0, -5.0), Some(false)),
                (at(0.0, -2.0), Some(true)),
                (at(0.0, -2.0), Some(false)),
            ],
        );
        let path = vec![
            Pt::new(-6 * G, -5 * G),
            Pt::new(0, -5 * G),
            Pt::new(0, -2 * G),
        ];
        assert_eq!(ev, [Event::WireDone(path)]);
        assert!(s.draft.is_empty());
    }
}
