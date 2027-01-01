//! Painting. Widths are in points and capped, so zooming in never makes the drawing heavy.
use super::GRID;
use super::geom::{Area, drawing_points, overlap, paper_area, points_box};
use super::labels::{GAP, Ink, Label, Scene};
use crate::View;
use cc_geom::{cross, place};
use cc_look::{EdaTokens, Tokens};
use cc_model::*;
use egui::{
    Align2, Color32, FontId, Mesh, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use std::collections::BTreeSet;

/// Labels stop growing here when zooming in.
const LABEL: f32 = 13.0;
/// Smaller text is not drawn.
const READABLE: f32 = 4.0;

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

/// Splits a simple polygon into triangles by cutting ears, so concave bodies are filled correctly.
pub(super) fn triangles(ring: &[Pt]) -> Vec<[usize; 3]> {
    if ring.len() > 256 {
        // Cutting ears is slow for long rings; a fan is right for the round shapes that have so many points.
        return (2..ring.len()).map(|i| [0, i - 1, i]).collect();
    }
    let area = |r: &[Pt]| {
        (1..r.len().saturating_sub(1))
            .map(|i| cross(r[0], r[i], r[i + 1]))
            .sum::<i128>()
    };
    let turn = area(ring).signum();
    let mut left: Vec<usize> = (0..ring.len()).collect();
    let mut out = Vec::new();
    while left.len() > 3 {
        let n = left.len();
        let ear = (0..n).find(|i| {
            let [a, b, c] = [left[(i + n - 1) % n], left[*i], left[(i + 1) % n]];
            let [p, q, r] = [ring[a], ring[b], ring[c]];
            let side = |u, v, w| cross(u, v, w).signum() * turn;
            side(p, q, r) >= 0
                && !left.iter().any(|k| {
                    let t = ring[*k];
                    ![p, q, r].contains(&t)
                        && side(p, q, t) >= 0
                        && side(q, r, t) >= 0
                        && side(r, p, t) >= 0
                })
        });
        // A ring that crosses itself has no ear left; what was cut so far is kept.
        let Some(i) = ear else { return out };
        out.push([left[(i + n - 1) % n], left[i], left[(i + 1) % n]]);
        left.remove(i);
    }
    if let [a, b, c] = left[..] {
        out.push([a, b, c]);
    }
    out
}
/// How the items of a sheet are drawn.
#[derive(Default)]
pub(super) struct Marks {
    pub selected: BTreeSet<Item>,
    /// Parts that have fields of their own in this channel
    pub differs: BTreeSet<SymbolId>,
    pub hover: Option<Item>,
    /// Items that are being dragged, and how far
    pub moving: BTreeSet<Item>,
    pub by: Pt,
    /// Show every open pin and port, because a wire can end there
    pub wiring: bool,
}
pub(super) struct Pen<'a> {
    pub painter: &'a egui::Painter,
    pub view: View,
    pub rect: Rect,
    pub eda: EdaTokens,
    pub tok: Tokens,
}
impl Pen<'_> {
    pub fn px(&self, nm: i64) -> f32 {
        (nm as f64 * self.view.scale) as f32
    }
    /// On the centre of a device pixel, so straight lines are equally sharp everywhere.
    pub fn at(&self, p: Pt) -> Pos2 {
        let ppp = self.painter.pixels_per_point();
        let q = self.view.to_screen(self.rect, p);
        let c = |v: f32| ((v * ppp).floor() + 0.5) / ppp;
        pos2(c(q.x), c(q.y))
    }
    fn box_of(&self, (a, b): Area) -> Rect {
        Rect::from_two_pos(self.at(a), self.at(b))
    }
    pub fn wire_width(&self) -> f32 {
        self.px(175_000).clamp(1.0, 1.75)
    }
    fn symbol_width(&self) -> f32 {
        self.px(150_000).clamp(1.0, 1.5)
    }
    /// Not `line_segment`: egui would round that a second time, so a pin and its wire would not line up.
    fn line(&self, a: Pos2, b: Pos2, stroke: Stroke) {
        self.painter.line(vec![a, b], stroke);
    }
    pub fn path(&self, path: &[Pt], stroke: Stroke) {
        let v = path.iter().map(|q| self.at(*q)).collect();
        self.painter.line(v, stroke);
    }
    pub fn cross(&self, q: Pt, stroke: Stroke) {
        let (c, r) = (self.at(q), self.px(GAP).clamp(3.0, 6.0));
        for d in [vec2(r, r), vec2(r, -r)] {
            self.line(c - d, c + d, stroke);
        }
    }
    /// Marks the point where a wire will connect.
    pub fn target(&self, q: Pt) {
        let stroke = Stroke::new(1.5, self.eda.selection);
        self.painter.circle_stroke(self.at(q), 6.0, stroke);
    }
    /// Text of the drawing itself, in the size it was given.
    fn text(&self, at: Pt, text: &str, nm: i64, rot: Angle, color: Color32) {
        let size = self.px(nm);
        if size < READABLE {
            return;
        }
        let font = FontId::proportional(size.min(96.0));
        let galley = self.painter.layout_no_wrap(text.into(), font, color);
        let at = self.at(at);
        let pos = at - galley.size() / 2.0;
        // Never upside down.
        let turn = if rot.0.rem_euclid(180_000) == 90_000 {
            -std::f32::consts::FRAC_PI_2
        } else {
            0.0
        };
        let shape = egui::epaint::TextShape::new(pos, galley, color);
        self.painter
            .add(shape.with_angle_and_anchor(turn, Align2::CENTER_CENTER));
    }
    fn label(&self, l: &Label, by: Pt, color: Color32, own: bool) {
        let size = self.px(l.size).min(LABEL * l.size as f32 / GRID as f32);
        if size < READABLE {
            return;
        }
        let at = self.at(l.at + by);
        if !self.rect.expand(400.0).contains(at) {
            return;
        }
        let font = match l.ink {
            Ink::Text | Ink::Pin => FontId::proportional(size),
            Ink::Net => FontId::monospace(size),
        };
        let mut job = egui::text::LayoutJob::default();
        let mut color = color;
        for (i, line) in l.text.split_inclusive('\n').enumerate() {
            if i > 0 {
                color = self.tok.text_dim;
            }
            if own && (i > 0 || !l.text.contains('\n')) {
                color = self.tok.accent;
            }
            job.append(line, 0.0, egui::TextFormat::simple(font.clone(), color));
        }
        job.halign = l.anchor.x();
        let galley = self.painter.layout_job(job);
        // `halign` already places the galley left or right of its origin.
        let area = l.anchor.anchor_size(at, galley.size());
        let top = area.top();
        if l.ink == Ink::Net {
            // A tinted plate ties the name to its wire.
            let back = area.expand2(vec2(4.0, 2.0));
            let fill = self.eda.net_label.gamma_multiply(0.13);
            self.painter.rect_filled(back, 5.0, fill);
        }
        if own {
            // The same dot as in the parts table.
            let q = area.right_center() + vec2(6.0, 0.0);
            self.painter.circle_filled(q, 2.5, self.tok.accent);
        }
        self.painter.galley(pos2(at.x, top), galley, color);
    }
    fn drawing(&self, d: &Drawing, to: impl Fn(Pt) -> Pt, stroke: Stroke, fill: Color32) {
        let at = |q: &Pt| self.at(to(*q));
        match &d.kind {
            DrawingKind::Seg(Seg::Line { a, b }) => {
                self.line(at(a), at(b), stroke);
            }
            DrawingKind::Seg(Seg::Arc { a, mid, b }) => {
                self.painter.line(arc(at(a), at(mid), at(b)), stroke);
            }
            DrawingKind::Circle { c, r } => {
                self.painter.circle(at(c), self.px(r.0), fill, stroke);
            }
            DrawingKind::Poly(q) => {
                if fill != Color32::TRANSPARENT {
                    let mut mesh = Mesh::default();
                    q.outer
                        .iter()
                        .for_each(|q| mesh.colored_vertex(at(q), fill));
                    for [a, b, c] in triangles(&q.outer) {
                        mesh.add_triangle(a as u32, b as u32, c as u32);
                    }
                    self.painter.add(mesh);
                }
                let ring = q.outer.iter().map(at).collect();
                self.painter.add(Shape::closed_line(ring, stroke));
            }
            DrawingKind::Text {
                at,
                text,
                height,
                rot,
            } => {
                self.text(to(*at), text, height.0, *rot, stroke.color);
            }
        }
    }
    pub fn symbol(&self, part: &Part, y: (Pt, Angle, bool), color: Color32) {
        let to = |q: Pt| place(q, y.0, y.1, y.2);
        let stroke = Stroke::new(self.symbol_width(), color);
        for d in &part.drawings {
            self.drawing(d, to, stroke, self.eda.symbol_fill);
        }
    }
    /// A shape of the sheet as it will look once it is placed.
    pub fn shape(&self, d: &Drawing, color: Color32) {
        let stroke = Stroke::new(self.px(d.width.0).clamp(1.0, 4.0), color);
        self.drawing(d, |q| q, stroke, Color32::TRANSPARENT);
    }
    fn child(&self, c: &SheetRef) {
        let stroke = Stroke::new(self.symbol_width(), self.eda.symbol);
        let r = self.box_of((c.at, c.at + c.size));
        if c.repeat > 0 {
            // A pile of sheets.
            let by = self.px(GAP).clamp(3.0, 6.0);
            for k in [2.0, 1.0] {
                let r = r.translate(Vec2::splat(k * by));
                self.painter
                    .rect(r, 2.0, self.eda.symbol_fill, stroke, StrokeKind::Middle);
            }
        }
        self.painter
            .rect(r, 2.0, self.eda.symbol_fill, stroke, StrokeKind::Middle);
        for (_, q) in &c.ports {
            let side = self.px(GAP * 2).clamp(4.0, 8.0);
            let r = Rect::from_center_size(self.at(*q), Vec2::splat(side));
            self.painter.rect_filled(r, 1.0, self.eda.net_label);
        }
    }
    /// The outline of one item: selected or under the pointer.
    fn outline(&self, sheet: &Sheet, area: Option<Area>, item: &Item, stroke: Stroke) {
        let frame = |a: Area| {
            // Not over the designator and the value beside the symbol.
            let room = (GAP as f64 * 0.6 * self.view.scale).clamp(1.5, 5.0);
            let r = self.box_of(a).expand(room as f32);
            self.painter.rect_stroke(r, 3.0, stroke, StrokeKind::Middle);
        };
        match item {
            Item::Wire(_, id) => {
                if let Some(w) = sheet.wires.get(id) {
                    let wide = self.wire_width() + 2.0 * stroke.width;
                    self.path(&w.path, Stroke::new(wide, stroke.color));
                }
            }
            Item::Shape(_, id) if area.is_none() => {
                if let Some(d) = sheet.shapes.get(id) {
                    let wide = self.px(d.width.0).clamp(1.0, 4.0) + 2.0 * stroke.width;
                    let under = Stroke::new(wide, stroke.color);
                    self.drawing(d, |q| q, under, Color32::TRANSPARENT);
                }
            }
            Item::Sheet(_, id) => {
                let all = sheet.children.iter().filter(|c| c.sheet == *id);
                all.for_each(|c| frame((c.at, c.at + c.size)));
            }
            _ => {
                if let Some(a) = area {
                    frame(a);
                }
            }
        }
    }
    /// Everything on a sheet. `c` belongs to the sheet before a drag, `sheet` is how it looks now.
    pub fn sheet(&self, p: &Project, id: SheetId, sheet: &Sheet, c: &Scene, m: &Marks) {
        let (tok, eda) = (&self.tok, &self.eda);
        let shown: Area = (
            self.view.to_world(self.rect, self.rect.min),
            self.view.to_world(self.rect, self.rect.max),
        );
        let by = |item: &Item| {
            if m.moving.contains(item) {
                m.by
            } else {
                Pt::default()
            }
        };
        let marked = |item: &Item| {
            if m.selected.contains(item) {
                Some(Stroke::new(2.0, eda.selection))
            } else if m.hover.as_ref() == Some(item) {
                Some(Stroke::new(1.0, eda.selection.gamma_multiply(0.75)))
            } else {
                None
            }
        };
        for (k, d) in &sheet.shapes {
            let item = Item::Shape(id, *k);
            if let Some(stroke) = marked(&item) {
                let text = c.texts.iter().find(|x| x.0 == *k);
                let area = text.map(|x| (x.1.0 + by(&item), x.1.1 + by(&item)));
                self.outline(sheet, area, &item, stroke);
            }
            self.shape(d, tok.text_dim);
        }
        for r in &sheet.children {
            self.child(r);
            let item = Item::Sheet(id, r.sheet);
            if let Some(stroke) = marked(&item) {
                self.outline(sheet, None, &item, stroke);
            }
        }
        let wire = Stroke::new(self.wire_width(), eda.wire);
        for (k, w) in &sheet.wires {
            let item = Item::Wire(id, *k);
            let seen = w.path.windows(2).any(|s| {
                let (a, b) = (s[0], s[1]);
                a.x.min(b.x) <= shown.1.x
                    && a.x.max(b.x) >= shown.0.x
                    && a.y.min(b.y) <= shown.1.y
                    && a.y.max(b.y) >= shown.0.y
            });
            if !seen {
                continue;
            }
            if let Some(stroke) = marked(&item) {
                self.outline(sheet, None, &item, stroke);
            }
            let bus = |n: &str| cc_net::bus_members(&p.harnesses, n).is_some();
            let bus = w.net_name.as_deref().is_some_and(bus);
            let wide = Stroke::new(2.5 * wire.width, wire.color);
            self.path(&w.path, if bus { wide } else { wire });
        }
        let room = Pt::new(2 * GRID, 2 * GRID);
        for ((k, y), (_, (a, b))) in sheet.symbols.iter().zip(&c.boxes) {
            let item = Item::Symbol(id, *k);
            let area = (*a + by(&item), *b + by(&item));
            let Some(part) = p.shown_part(y) else {
                continue;
            };
            if !overlap((area.0 - room, area.1 + room), shown) {
                continue;
            }
            let fitted = y.fields.get("dnp").is_none_or(|v| v != "yes");
            let ink = if fitted {
                eda.symbol
            } else {
                eda.symbol.gamma_multiply(0.45)
            };
            self.symbol(&part, (y.at, y.rot, y.mirror), ink);
            if !fitted {
                self.unfitted(&part, y);
            }
            if let Some(stroke) = marked(&item) {
                self.outline(sheet, Some(area), &item, stroke);
            }
        }
        // While something is dragged, contacts change at every step.
        let (dots, open) = if m.moving.is_empty() {
            (c.dots.clone(), c.open.clone())
        } else {
            super::geom::joints(p, sheet)
        };
        let far = self.rect.expand(8.0);
        let r = self.px(350_000).clamp(1.5, 3.5);
        for q in dots
            .iter()
            .map(|q| self.at(*q))
            .filter(|q| far.contains(*q))
        {
            self.painter.circle_filled(q, r, eda.junction);
        }
        for q in &sheet.no_connects {
            self.cross(*q, Stroke::new(self.wire_width(), tok.warning));
        }
        let r = self.px(250_000).clamp(1.0, 3.0);
        if r > 1.5 {
            let color = if m.wiring { eda.selection } else { eda.pin };
            for q in open
                .iter()
                .map(|q| self.at(*q))
                .filter(|q| far.contains(*q))
            {
                self.painter
                    .circle(q, r, tok.canvas, Stroke::new(1.0, color));
            }
        }
        for l in &c.labels {
            let moves = m.moving.contains(&l.owner);
            // A wire that is being pulled gets its label back when the drag ends.
            let pulled = |w: &WireId| {
                !m.moving.is_empty()
                    && !moves
                    && c.path_of(w) != sheet.wires.get(w).map(|w| &w.path)
            };
            if matches!(&l.owner, Item::Wire(_, w) if pulled(w)) {
                continue;
            }
            let color = match l.ink {
                Ink::Text => tok.text,
                Ink::Net => eda.net_label,
                Ink::Pin => eda.pin,
            };
            let own = l.ink == Ink::Text
                && matches!(&l.owner, Item::Symbol(_, k) if m.differs.contains(k));
            self.label(l, if moves { m.by } else { Pt::default() }, color, own);
        }
    }
    /// A thin cross over the body of a part that is not fitted.
    fn unfitted(&self, part: &Part, y: &Symbol) {
        let pin = |q: &Pt| part.pins.iter().any(|n| n.at == *q);
        // Without the pins, whose lines reach further out than the body.
        let body = part.drawings.iter().filter(
            |d| !matches!(&d.kind, DrawingKind::Seg(Seg::Line { a, b }) if pin(a) || pin(b)),
        );
        let r = self.box_of(points_box(drawing_points(body), y)).expand(3.0);
        let stroke = Stroke::new(1.0, self.tok.error.gamma_multiply(0.8));
        self.line(r.left_top(), r.right_bottom(), stroke);
        self.line(r.right_top(), r.left_bottom(), stroke);
    }
    /// One level of faint dots that fades with the zoom, and every fifth dot stronger.
    pub fn grid(&self) {
        let mut step = GRID;
        while self.px(step) < 9.0 {
            step *= 5;
        }
        let shown = ((self.px(step) - 9.0) / 9.0).clamp(0.0, 1.0);
        let ppp = self.painter.pixels_per_point();
        let (a, b) = (
            self.view.to_world(self.rect, self.rect.min),
            self.view.to_world(self.rect, self.rect.max),
        );
        let mut mesh = Mesh::default();
        for i in a.x.0.div_euclid(step)..=b.x.0.div_euclid(step) {
            for j in a.y.0.div_euclid(step)..=b.y.0.div_euclid(step) {
                let major = i % 5 == 0 && j % 5 == 0;
                if !major && shown < 0.05 {
                    continue;
                }
                let color = if major {
                    self.tok.grid_major
                } else {
                    self.tok.grid.gamma_multiply(shown)
                };
                let side = if major { 2.0 } else { 1.0 };
                let q = self.at(Pt::new(i * step, j * step));
                let side = (side * ppp).round() / ppp;
                let half = Vec2::splat(0.5 / ppp);
                mesh.add_colored_rect(Rect::from_min_size(q - half, Vec2::splat(side)), color);
            }
        }
        self.painter.add(mesh);
    }
    /// Drawing frame with zone letters and the title block, for a sheet with a paper size.
    pub fn frame(&self, p: &Project, id: SheetId, sheet: &Sheet) {
        let Some((a, b)) = paper_area(&sheet.paper) else {
            return;
        };
        let line = Stroke::new(1.0, self.tok.text_dim.gamma_multiply(0.55));
        let (faint, dim, ink) = (
            Stroke::new(1.0, self.tok.border),
            self.tok.text_dim,
            self.tok.text,
        );
        let mm = |x: f64, y: f64| Pt::mm(x, y);
        self.painter
            .rect_stroke(self.box_of((a, b)), 0.0, faint, StrokeKind::Middle);
        let (outer, inner) = (mm(5.0, 5.0), mm(10.0, 10.0));
        for d in [outer, inner] {
            self.painter
                .rect_stroke(self.box_of((a + d, b - d)), 0.0, line, StrokeKind::Middle);
        }
        // Zones of about 50 mm: numbers across, letters down.
        let size = b - a;
        for across in [true, false] {
            let len = if across { size.x } else { size.y }.to_mm() - 20.0;
            let n = ((len / 50.0).round() as i64).max(2);
            for i in 0..n {
                let at = |f: f64| 10.0 + len * f / n as f64;
                let name = if across {
                    (i + 1).to_string()
                } else {
                    char::from(b'A' + (i as u8).min(25)).to_string()
                };
                for far in [false, true] {
                    let q = |along: f64, depth: f64| {
                        let depth = if far {
                            if across { size.y } else { size.x }.to_mm() - depth
                        } else {
                            depth
                        };
                        a + if across {
                            mm(along, depth)
                        } else {
                            mm(depth, along)
                        }
                    };
                    self.text(q(at(i as f64 + 0.5), 7.5), &name, 2_500_000, Angle(0), dim);
                    if i > 0 {
                        self.path(&[q(at(i as f64), 5.0), q(at(i as f64), 10.0)], line);
                    }
                }
            }
        }
        // The title block: caption, value, column, top and bottom row in millimetres.
        let corner = b - inner;
        let info = |k: &str| p.info.get(k).cloned().unwrap_or_default();
        let sheets = p.sheets.len().max(1);
        let number = super::sheet_number(p, id);
        let title = match info("title") {
            t if t.is_empty() => p.name.clone(),
            t => t,
        };
        let cells = [
            ("Title", title, (0.0, 76.0), (0.0, 14.0), 4.0),
            ("Company", info("company"), (0.0, 76.0), (14.0, 23.0), 2.8),
            ("Author", info("author"), (0.0, 76.0), (23.0, 32.0), 2.8),
            ("Sheet", sheet.name.clone(), (76.0, 120.0), (0.0, 14.0), 2.8),
            (
                "Page",
                format!("{number} of {sheets}"),
                (76.0, 98.0),
                (14.0, 23.0),
                2.8,
            ),
            (
                "Size",
                sheet.paper.clone(),
                (98.0, 120.0),
                (14.0, 23.0),
                2.8,
            ),
            (
                "Revision",
                info("revision"),
                (76.0, 98.0),
                (23.0, 32.0),
                2.8,
            ),
            ("Date", info("date"), (98.0, 120.0), (23.0, 32.0), 2.8),
        ];
        for (caption, value, (x0, x1), (y0, y1), height) in cells {
            let at = |x: f64, y: f64| corner - mm(120.0 - x, 32.0 - y);
            let r = self.box_of((at(x0, y0), at(x1, y1)));
            self.painter
                .rect(r, 0.0, self.tok.canvas, line, StrokeKind::Middle);
            let cell = self
                .painter
                .with_clip_rect(r.shrink(1.0).intersect(self.painter.clip_rect()));
            let put = |y: f64, align, text: &str, height: f64, color| {
                let size = self.px(Nm::mm(height).0);
                if size >= READABLE - 1.0 {
                    let font = FontId::proportional(size.min(48.0));
                    cell.text(self.at(at(x0 + 2.0, y)), align, text, font, color);
                }
            };
            put(y0 + 1.0, Align2::LEFT_TOP, caption, 1.9, dim);
            put(y1 - 1.0, Align2::LEFT_BOTTOM, &value, height, ink);
        }
    }
    /// What the active tool needs next, beside the pointer.
    pub fn hint(&self, pointer: Pos2, text: &str) {
        let font = FontId::proportional(Tokens::BODY - 1.0);
        let galley = self
            .painter
            .layout_no_wrap(text.into(), font, self.tok.text);
        let size = galley.size() + vec2(12.0, 8.0);
        let mut min = pointer + vec2(16.0, 18.0);
        // Near the right or bottom edge it goes to the other side of the pointer.
        if min.x + size.x > self.rect.right() - 4.0 {
            min.x = pointer.x - 12.0 - size.x;
        }
        if min.y + size.y > self.rect.bottom() - 4.0 {
            min.y = pointer.y - 12.0 - size.y;
        }
        let r = Rect::from_min_size(min, size);
        let edge = Stroke::new(1.0, self.tok.border);
        self.painter
            .rect(r, 4.0, self.tok.panel, edge, StrokeKind::Inside);
        self.painter
            .galley(min + vec2(6.0, 4.0), galley, self.tok.text);
    }
    /// The rubber band: solid to the right (encloses), dashed to the left (touches).
    pub fn band(&self, from: Pt, to: Pt) {
        let (a, b) = (self.at(from), self.at(to));
        let r = Rect::from_two_pos(a, b);
        let line = Stroke::new(1.0, self.eda.selection);
        self.painter
            .rect_filled(r, 0.0, self.eda.selection.gamma_multiply(0.12));
        if b.x >= a.x {
            self.painter.rect_stroke(r, 0.0, line, StrokeKind::Middle);
        } else {
            let ring = [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
                r.left_top(),
            ];
            self.painter
                .extend(Shape::dashed_line(&ring, line, 5.0, 4.0));
        }
    }
}
