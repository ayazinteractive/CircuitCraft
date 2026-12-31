//! Paints the board. Colors always come from the dark theme.
use super::geometry::*;
use super::{Rats, State, tools};
use crate::View;
use cc_look::{EdaTokens, Tokens};
use cc_model::*;
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2};
use std::collections::{BTreeSet, HashSet};

/// Smallest pad, in points, that gets a label.
const LABEL_ROOM: f32 = 18.0;
const FINDING_R: f32 = 7.0;

/// The color of a layer on the canvas and everywhere it is listed.
pub fn layer_color(l: LayerId, e: &EdaTokens, t: &Tokens) -> Color32 {
    match l {
        F_CU => e.f_cu,
        B_CU => e.b_cu,
        F_SILK => e.silk,
        B_SILK => e.silk.lerp_to_gamma(e.b_cu, 0.45),
        F_MASK => e.mask,
        B_MASK => e.mask.lerp_to_gamma(e.b_cu, 0.45),
        EDGE => e.edge,
        LayerId(n) if n < B_CU.0 => e.inner[(usize::from(n) + 5) % 6],
        _ => t.text_dim,
    }
}

pub(super) struct Draw {
    pub p: Painter,
    pub r: Rect,
    pub v: View,
    pub e: EdaTokens,
    pub t: Tokens,
}
impl Draw {
    fn at(&self, q: Pt) -> Pos2 {
        self.v.to_screen(self.r, q)
    }
    fn px(&self, nm: i64) -> f32 {
        (nm as f64 * self.v.scale) as f32
    }
    fn color(&self, l: LayerId) -> Color32 {
        layer_color(l, &self.e, &self.t)
    }
    fn visible(&self, pts: &[Pos2], pad: f32) -> bool {
        Rect::from_points(pts).expand(pad).intersects(self.r)
    }
    fn path(&self, pts: &[Pt], width: i64, c: Color32) {
        self.stroke(pts, self.px(width).max(1.0), c);
    }
    /// `w` in points; round ends when it is wide enough to see them.
    fn stroke(&self, pts: &[Pt], w: f32, c: Color32) {
        let v: Vec<_> = pts.iter().map(|q| self.at(*q)).collect();
        if !self.visible(&v, w) {
            return;
        }
        for s in v.windows(2) {
            self.p.line_segment([s[0], s[1]], Stroke::new(w, c));
        }
        if w > 2.0 {
            for q in v {
                self.p.circle_filled(q, w / 2.0, c);
            }
        }
    }
    fn dashed(&self, pts: &[Pt], w: f32, c: Color32) {
        let v: Vec<_> = pts.iter().map(|q| self.at(*q)).collect();
        // Far outside the view a dashed line would be millions of dashes.
        if !self.visible(&v, w) {
            return;
        }
        let long = v.windows(2).any(|s| s[0].distance(s[1]) > 20_000.0);
        if long {
            self.stroke(pts, w, c);
        } else {
            self.p
                .extend(Shape::dashed_line(&v, Stroke::new(w, c), 6.0, 4.0));
        }
    }
    /// Even-odd scanline fill, for concave areas and areas with holes.
    fn fill(&self, rings: &[Vec<Pt>], c: Color32) {
        let step = 1.0 / self.p.ctx().pixels_per_point();
        let top = self.r.top();
        let rows = (self.r.height() / step).ceil().max(0.0) as usize;
        let mut xs = vec![Vec::new(); rows];
        for w in rings.iter().flat_map(|v| v.windows(2)) {
            let (a, b) = (self.at(w[0]), self.at(w[1]));
            let (a, b) = if a.y <= b.y { (a, b) } else { (b, a) };
            let row = |y: f32| (((y - top) / step - 0.5).ceil().max(0.0) as usize).min(rows);
            for (i, x) in xs.iter_mut().enumerate().take(row(b.y)).skip(row(a.y)) {
                let y = top + (i as f32 + 0.5) * step;
                x.push(a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y));
            }
        }
        let mut mesh = egui::Mesh::default();
        for (i, x) in xs.iter_mut().enumerate() {
            x.sort_by(f32::total_cmp);
            let y = top + i as f32 * step;
            for s in x.as_chunks::<2>().0 {
                let (l, r) = (s[0].max(self.r.left()), s[1].min(self.r.right()));
                if l < r {
                    let q = Rect::from_min_max(Pos2::new(l, y), Pos2::new(r, y + step));
                    mesh.add_colored_rect(q, c);
                }
            }
        }
        self.p.add(mesh);
    }
    /// A filled area in a solid color with smooth edges.
    fn area(&self, rings: &[Vec<Pt>], c: Color32) {
        self.fill(rings, c);
        rings.iter().for_each(|v| self.stroke(v, 1.0, c));
    }
    /// Diagonal lines inside a closed ring.
    fn hatch(&self, ring: &[Pt], c: Color32) {
        const STEP: f32 = 9.0;
        let v: Vec<_> = ring.iter().map(|q| self.at(*q)).collect();
        // Lines of equal x + y; only those that cross the view.
        let (lo, hi) = (self.r.min.x + self.r.min.y, self.r.max.x + self.r.max.y);
        for k in (lo / STEP) as i32..=(hi / STEP) as i32 {
            let k = k as f32 * STEP;
            let mut xs: Vec<f32> = v
                .windows(2)
                .filter_map(|w| {
                    let (a, b) = (w[0].x + w[0].y - k, w[1].x + w[1].y - k);
                    ((a <= 0.0) != (b <= 0.0)).then(|| w[0].x + (w[1].x - w[0].x) * a / (a - b))
                })
                .collect();
            xs.sort_by(f32::total_cmp);
            for s in xs.as_chunks::<2>().0 {
                let line = [pos2(s[0], k - s[0]), pos2(s[1], k - s[1])];
                self.p.line_segment(line, Stroke::new(1.0, c));
            }
        }
    }
    /// Dots that fade in as they move apart; every tenth stays.
    fn grid(&self) {
        const NEAR: f32 = 10.0;
        let mut step = 100_000_i64;
        while self.px(step) < NEAR {
            step *= 10;
        }
        let (lo, hi) = (
            self.v.to_world(self.r, self.r.min),
            self.v.to_world(self.r, self.r.max),
        );
        let fade = ((self.px(step) - NEAR) / NEAR).clamp(0.0, 1.0);
        let major = self.t.text_dim.gamma_multiply(0.6);
        let minor = self.t.text_dim.gamma_multiply(0.15 + 0.3 * fade);
        let mut mesh = egui::Mesh::default();
        for i in lo.x.0.div_euclid(step)..=hi.x.0.div_euclid(step) {
            for k in lo.y.0.div_euclid(step)..=hi.y.0.div_euclid(step) {
                let big = i % 10 == 0 && k % 10 == 0;
                let q = self.at(Pt::new(i * step, k * step));
                let half = if big { 1.0 } else { 0.5 };
                mesh.add_colored_rect(
                    Rect::from_center_size(q, vec2(2.0 * half, 2.0 * half)),
                    if big { major } else { minor },
                );
            }
        }
        self.p.add(mesh);
    }
    /// Text as the strokes that are manufactured; mirrored on the back like the board itself.
    fn text(
        &self,
        at: Pt,
        text: &str,
        height: Nm,
        width: i64,
        (rot, back): (i32, bool),
        c: Color32,
    ) {
        let h = self.px(height.0);
        let reach = h * (text.len() as f32 + 1.0);
        if h < 4.0 || !self.r.expand(reach).contains(self.at(at)) {
            return;
        }
        let w = self.px(width).clamp(1.0, (h / 5.0).max(1.0));
        for s in cc_fab::font::strokes(text, at, height, Angle(rot), back) {
            if let Seg::Line { a, b } = s {
                self.p
                    .line_segment([self.at(a), self.at(b)], Stroke::new(w, c));
            }
        }
    }
    fn drawing(&self, d: &Drawing, l: LayerId, f: Option<&Placed>, c: Color32) {
        let map = |q: Pt| f.map_or(q, |f| to_board(f, q));
        // The outline of a part is a guide, not copper: it stays thin.
        let w = self.px(d.width.0).max(1.0);
        let w = if f.is_some() && l.0 > B_CU.0 {
            w.min(1.25)
        } else {
            w
        };
        let v: Vec<Vec<_>> = lines(&d.kind)
            .into_iter()
            .map(|v| v.into_iter().map(map).collect())
            .collect();
        // Without a line width, a circle or polygon is an area.
        if d.width.0 == 0 && matches!(d.kind, DrawingKind::Circle { .. } | DrawingKind::Poly(_)) {
            self.fill(&v, c);
        } else {
            v.iter().for_each(|v| self.stroke(v, w, c));
        }
        if let DrawingKind::Text {
            at,
            text,
            height,
            rot,
        } = &d.kind
        {
            let rot = f.map_or(rot.0, |f| text_rot(f, *rot));
            let back = [B_SILK, B_CU, B_MASK, B_PASTE, LayerId(48)].contains(&l);
            self.text(map(*at), text, *height, d.width.0, (rot, back), c);
        }
    }
    fn pad(&self, f: &Placed, pad: &Pad, c: Color32) {
        let r = pad_ring(f, pad);
        let v: Vec<_> = r.iter().map(|q| self.at(*q)).collect();
        if v.len() < 3 || !self.visible(&v, 0.0) {
            return;
        }
        if matches!(pad.shape, PadShape::Polygon(_)) {
            self.area(&[closed(&r)], c);
        } else {
            self.p.add(Shape::convex_polygon(v, c, Stroke::NONE));
        }
    }
    /// Pin number and net name, when they fit.
    fn pad_label(&self, f: &Placed, pad: &Pad) {
        let (w, h) = (self.px(pad.size.x.0), self.px(pad.size.y.0));
        let turned = (f.rot.0 + pad.rot.0).rem_euclid(180_000) == 90_000;
        let room = if turned { vec2(h, w) } else { vec2(w, h) };
        let q = self.at(to_board(f, pad.at));
        if room.min_elem() < LABEL_ROOM || !self.r.expand(room.max_elem()).contains(q) {
            return;
        }
        let net = f.nets.get(&pad.number).map_or("", crate::net_label);
        let two = !net.is_empty() && room.y >= 2.5 * LABEL_ROOM;
        let line = |text: &str, dy: f32, most: f32| {
            let fit = room.x * 0.9 / (0.62 * text.chars().count().max(1) as f32);
            let size = most.min(fit).min(16.0);
            if size >= 7.0 {
                let at = q + vec2(0.0, dy);
                let font = FontId::monospace(size);
                // A dark edge keeps the text readable on every copper color and over a hole.
                for d in [
                    vec2(1.0, 0.0),
                    vec2(-1.0, 0.0),
                    vec2(0.0, 1.0),
                    vec2(0.0, -1.0),
                ] {
                    let edge = self.e.board.gamma_multiply(0.7);
                    self.p
                        .text(at + d, Align2::CENTER_CENTER, text, font.clone(), edge);
                }
                self.p
                    .text(at, Align2::CENTER_CENTER, text, font, Color32::WHITE);
            }
        };
        if two {
            line(&pad.number, -room.y * 0.2, room.y * 0.32);
            line(net, room.y * 0.2, room.y * 0.32);
        } else {
            line(&pad.number, 0.0, room.y * 0.6);
        }
    }
    /// Everything on the board except the items of `skip`; `hot` nets are drawn brighter.
    fn items(&self, b: &Board, s: &State, skip: Option<&Board>, hot: &[&NetName]) {
        let vis = |l: LayerId| s.shows(l);
        let one = s.selected.iter().any(|i| matches!(i, Item::Net(_)));
        let tint = |c: Color32, net: &Option<NetName>| {
            let own = net.as_ref().and_then(|n| s.colors.get(n));
            // Some of the layer's color stays, so the layers can still be told apart.
            let c = own.map_or(c, |own| c.lerp_to_gamma(*own, 0.7));
            if one && !net.as_ref().is_some_and(|n| hot.contains(&n)) {
                // With a net picked, all others step back.
                c.lerp_to_gamma(self.e.board, 0.75)
            } else if net.as_ref().is_some_and(|n| hot.contains(&n)) {
                c.lerp_to_gamma(Color32::WHITE, 0.45)
            } else {
                c
            }
        };
        let fps: Vec<&Placed> = b
            .footprints
            .iter()
            .filter(|(id, _)| skip.is_none_or(|g| !g.footprints.contains_key(id)))
            .map(|(_, f)| f)
            .filter(|f| {
                let (lo, hi) = fp_bounds(f);
                self.visible(&[self.at(lo), self.at(hi)], 40.0)
            })
            .collect();
        let net_of = |f: &Placed, q: &Pad| f.nets.get(&q.number).cloned();

        let mut layers: BTreeSet<LayerId> = [F_CU, B_CU, s.active].into();
        layers.extend(b.tracks.values().map(|t| t.layer));
        layers.extend(b.zones.values().flat_map(|z| z.layers.iter().copied()));
        layers.retain(|l| l.0 <= B_CU.0 && vis(*l));
        let mut layers: Vec<_> = layers.into_iter().rev().collect();
        layers.sort_by_key(|l| *l == s.active);
        for l in layers {
            let dim = if l == s.active { 0.0 } else { 0.5 };
            let c = self.color(l).lerp_to_gamma(self.e.board, dim);
            for (id, z) in b.zones.iter().filter(|(_, z)| z.layers.contains(&l)) {
                if skip.is_some_and(|g| g.zones.contains_key(id)) {
                    continue;
                }
                // A stale fill is drawn faded.
                let fresh = z.filled_at.is_some() || s.pouring;
                for poly in z.fill.get(&l).into_iter().flatten() {
                    let v = lines(&DrawingKind::Poly(poly.clone()));
                    let c = tint(c, &z.net);
                    match (fresh, is_teardrop(z)) {
                        (true, true) => self.area(&v, c),
                        // A bright plane would drown everything on it.
                        (true, false) => {
                            let hot = z.net.as_ref().is_some_and(|n| hot.contains(&n));
                            self.fill(&v, c.gamma_multiply(if hot { 0.22 } else { 0.35 }));
                        }
                        (false, _) => self.fill(&v, c.gamma_multiply(0.1)),
                    }
                }
                if is_teardrop(z) {
                    continue;
                }
                let edge = closed(&z.outline);
                if z.keepout {
                    self.hatch(&edge, c.gamma_multiply(0.5));
                }
                self.stroke(&edge, 1.0, c);
            }
            for (id, t) in b.tracks.iter().filter(|(_, t)| t.layer == l) {
                if skip.is_none_or(|g| !g.tracks.contains_key(id)) {
                    self.path(&seg_pts(&t.seg), t.width.0, tint(c, &t.net));
                    self.track_label(t);
                }
            }
            for f in &fps {
                for q in f.footprint.pads.iter().filter(|q| q.drill.is_none()) {
                    if on_layer(f, q, l) {
                        self.pad(f, q, tint(c, &net_of(f, q)));
                    }
                }
            }
        }
        if vis(F_CU) || vis(B_CU) || vis(s.active) {
            for (f, q) in fps
                .iter()
                .flat_map(|f| f.footprint.pads.iter().map(move |q| (f, q)))
            {
                let Some(d) = &q.drill else { continue };
                if !cc_fab::common::bare_hole(q) {
                    self.pad(f, q, tint(self.e.pad, &net_of(f, q)));
                }
                let hole = Pad {
                    size: d.size,
                    shape: PadShape::Oval,
                    ..q.clone()
                };
                self.pad(f, &hole, self.t.canvas);
                if !d.plated {
                    self.p.add(Shape::closed_line(
                        pad_ring(f, &hole).iter().map(|q| self.at(*q)).collect(),
                        Stroke::new(1.0, self.e.via),
                    ));
                }
            }
        }
        for (id, v) in b.vias.iter().filter(|(_, v)| vis(v.from) || vis(v.to)) {
            let q = self.at(v.at);
            let gone = skip.is_some_and(|g| g.vias.contains_key(id));
            if !gone && self.visible(&[q], self.px(v.size.0)) {
                let (r, hole) = (self.px(v.size.0) / 2.0, self.px(v.drill.0) / 2.0);
                // A dark edge sets it off from copper of any color.
                if r > 3.0 {
                    let edge = self.e.board.gamma_multiply(0.6);
                    self.p.circle_filled(q, r + 1.0, edge);
                }
                self.p.circle_filled(q, r, tint(self.e.via, &v.net));
                self.p.circle_filled(q, hole, self.t.canvas);
                if r > 8.0 {
                    // The plated wall of the hole.
                    let wall = Stroke::new((r * 0.12).min(3.0), self.e.pad);
                    self.p.circle_stroke(q, hole, wall);
                }
            }
        }
        for f in &fps {
            for q in &f.footprint.pads {
                if q.drill.is_some() || q.layers.iter().any(|l| vis(flip(*l, f.back))) {
                    self.pad_label(f, q);
                }
            }
            for d in &f.footprint.drawings {
                let l = flip(d.layer, f.back);
                if vis(l) {
                    // Outlines that are not printed are the quietest.
                    let k = if [F_SILK, B_SILK].contains(&l) {
                        0.8
                    } else {
                        0.35
                    };
                    self.drawing(d, l, Some(f), self.color(l).gamma_multiply(k));
                }
            }
        }
        for (id, d) in b.drawings.iter().filter(|(_, d)| vis(d.layer)) {
            if skip.is_none_or(|g| !g.drawings.contains_key(id)) {
                let dim = d.layer.0 <= B_CU.0 && d.layer != s.active;
                let c = self.color(d.layer);
                let c = if dim {
                    c.lerp_to_gamma(self.e.board, 0.5)
                } else {
                    c
                };
                self.drawing(d, d.layer, None, c);
            }
        }
    }
    /// Designators where the fabrication files print them; over everything else, so vias do not cut them.
    fn designators(&self, base: &Board, s: &State, ghost: Option<&Board>) {
        for (id, f) in &base.footprints {
            let moved = ghost.and_then(|g| g.footprints.get(id));
            let Some(at) = s.labels.1.get(id).copied() else {
                continue;
            };
            let now = moved.unwrap_or(f);
            let silk = if now.back { B_SILK } else { F_SILK };
            if s.shows(silk) && !f.designator.is_empty() {
                let (at, height) = (now.at + at, cc_fab::common::HEIGHT);
                let c = self.color(silk);
                let pen = height.0 / 100 * 15;
                self.text(at, &f.designator, height, pen, (0, now.back), c);
            }
        }
    }
    /// The net name along a track that is wide and long enough on the screen.
    fn track_label(&self, t: &Track) {
        let (Some(net), Seg::Line { a, b }) = (&t.net, &t.seg) else {
            return;
        };
        let size = (self.px(t.width.0) * 0.7).min(13.0);
        if size < 8.0 {
            return;
        }
        let (a, b) = (self.at(*a), self.at(*b));
        // The middle of what is in view.
        let long = a.distance(b);
        let steps = (long / 40.0).ceil().clamp(1.0, 500.0) as usize;
        let seen = (0..=steps).map(|i| a + (b - a) * (i as f32 / steps as f32));
        let seen: Vec<_> = seen.filter(|q| self.r.contains(*q)).collect();
        let (Some(from), Some(to)) = (seen.first(), seen.last()) else {
            return;
        };
        let font = FontId::monospace(size);
        let text = self
            .p
            .layout_no_wrap(crate::net_label(net).to_owned(), font, Color32::WHITE);
        if from.distance(*to) < text.size().x + 12.0 {
            return;
        }
        let mut angle = (b - a).angle();
        if angle.abs() > std::f32::consts::FRAC_PI_2 + 0.01 {
            angle -= std::f32::consts::PI * angle.signum();
        }
        let half = egui::emath::Rot2::from_angle(angle) * (text.size() / 2.0);
        let at = from.lerp(*to, 0.5) - half;
        let ink = Color32::WHITE.gamma_multiply(0.85);
        self.p
            .add(egui::epaint::TextShape::new(at, text, ink).with_angle(angle));
    }
    /// The nets to show brighter: picked, under the pointer or being drawn.
    fn hot<'a>(&self, s: &'a State) -> Vec<&'a NetName> {
        let picked = s.selected.iter().filter_map(|i| match i {
            Item::Net(n) => Some(n),
            _ => None,
        });
        picked.chain(&s.hover_net).collect()
    }
    /// `ghost` holds the items being dragged, already moved.
    pub fn board(&self, p: &Project, b: &Board, s: &State, ghost: Option<&Board>) {
        let edge: Vec<_> = b.outline.iter().flat_map(|d| lines(&d.kind)).collect();
        let mut body = edge.clone();
        let cut = b.drawings.iter().filter(|(id, d)| {
            d.layer == EDGE && ghost.is_none_or(|g| !g.drawings.contains_key(id))
        });
        let moved = ghost.into_iter().flat_map(|g| &g.drawings);
        let cut = cut.chain(moved.filter(|d| d.1.layer == EDGE));
        body.extend(cut.flat_map(|(_, d)| lines(&d.kind)));
        // A little lighter than what is around it, so the board reads as an object.
        self.fill(&body, self.e.board.lerp_to_gamma(self.t.text, 0.06));
        if !s.hide_grid {
            self.grid();
        }
        let drawn = if s.tool == "track" {
            s.track_net(b)
        } else {
            None
        };
        let mut hot = self.hot(s);
        hot.extend(&drawn);
        self.items(b, s, ghost, &hot);
        if s.shows(EDGE) {
            for v in &edge {
                self.stroke(v, self.px(100_000).clamp(1.5, 3.0), self.e.edge);
            }
        }
        for r in p.rules.values() {
            if let Scope::Area(ring) = &r.scope {
                let c = self.t.warning.gamma_multiply(0.8);
                self.dashed(&closed(ring), 1.0, c);
                if let Some(q) = ring.iter().min_by_key(|q| (q.y, q.x)) {
                    let at = self.at(*q) + vec2(4.0, -4.0);
                    let font = FontId::proportional(Tokens::BODY - 1.0);
                    self.p.text(at, Align2::LEFT_BOTTOM, &r.name, font, c);
                }
            }
        }
        if let Some(g) = ghost {
            self.items(g, s, None, &hot);
        }
        self.designators(b, s, ghost);
        for item in &s.selected {
            let moving = ghost.filter(|_| movable(b, item));
            let b = moving.unwrap_or(b);
            // Selections are as blue as the bottom copper, so they get a dark edge.
            self.mark(b, item, 4.0, self.e.board.gamma_multiply(0.75));
            self.mark(b, item, 2.0, self.e.selection);
        }
        if let Some(item) = s.hover.as_ref().filter(|i| !s.selected.contains(i)) {
            self.mark(b, item, 1.0, self.t.text);
        }
        self.findings(s);
    }
    /// Thin lines for what is not routed. Those of the selected parts stand out and follow a drag.
    /// `b` is the board they were worked out for.
    pub fn rats(&self, b: &Board, s: &State, by: Option<Pt>, rats: &Rats) {
        let drawn = if s.tool == "track" {
            s.track_net(b)
        } else {
            None
        };
        let mut hot = self.hot(s);
        hot.extend(&drawn);
        let own: HashSet<Pt> = s
            .selected
            .iter()
            .filter_map(|i| match i {
                Item::Footprint(id) => b.footprints.get(id),
                _ => None,
            })
            .flat_map(|f| f.footprint.pads.iter().map(|q| to_board(f, q.at)))
            .collect();
        // Many lines together would hide the board, so they get quieter.
        let quiet = 0.38 * (400.0 / rats.len().max(1) as f32).clamp(0.3, 1.0);
        // While some of them matter more, the rest step back.
        let quiet = if own.is_empty() && s.draft.is_empty() {
            quiet
        } else {
            quiet * 0.45
        };
        let one = s.selected.iter().any(|i| matches!(i, Item::Net(_)));
        let quiet = if one { quiet * 0.35 } else { quiet };
        for (net, a, z) in rats.iter() {
            let end = |q: &Pt| match by {
                Some(by) if own.contains(q) => *q + by,
                _ => *q,
            };
            let v = [self.at(end(a)), self.at(end(z))];
            if !self.visible(&v, 1.0) {
                continue;
            }
            // A picked net is shown even when its lines are hidden.
            if s.quiet.contains(net) && !hot.contains(&net) {
                continue;
            }
            let strong = own.contains(a) || own.contains(z) || hot.contains(&net);
            let (w, k) = if strong { (1.5, 0.95) } else { (1.0, quiet) };
            let c = s.colors.get(net).copied().unwrap_or(self.e.ratsnest);
            self.p.line_segment(v, Stroke::new(w, c.gamma_multiply(k)));
        }
    }
    /// The outline of an item, for hover and selection.
    fn mark(&self, b: &Board, item: &Item, w: f32, c: Color32) {
        let st = Stroke::new(w, c);
        // Both sides of the item, so its own color stays visible.
        let along = |v: &[Pt], width: i64| {
            let half = self.px(width).max(1.0) / 2.0 + w;
            let v: Vec<_> = v.iter().map(|q| self.at(*q)).collect();
            for s in v.windows(2) {
                let n = (s[1] - s[0]).normalized().rot90() * half;
                self.p.line_segment([s[0] + n, s[1] + n], st);
                self.p.line_segment([s[0] - n, s[1] - n], st);
            }
            for q in v.first().into_iter().chain(v.last()) {
                self.p.circle_stroke(*q, half, st);
            }
        };
        match item {
            Item::Footprint(id) | Item::Pad(id, _) => {
                if let Some(f) = b.footprints.get(id) {
                    let (lo, hi) = fp_bounds(f);
                    let r = Rect::from_two_pos(self.at(lo), self.at(hi)).expand(4.0);
                    if self.r.intersects(r) {
                        self.p.rect_stroke(r, 2, st, StrokeKind::Outside);
                    }
                    if f.locked {
                        self.lock(r.right_top() + vec2(8.0, 2.0), c);
                    }
                }
            }
            Item::Track(id) => {
                if let Some(t) = b.tracks.get(id) {
                    along(&seg_pts(&t.seg), t.width.0);
                }
            }
            Item::Via(id) => {
                if let Some(v) = b.vias.get(id) {
                    self.p
                        .circle_stroke(self.at(v.at), self.px(v.size.0) / 2.0 + w, st);
                }
            }
            Item::Zone(id) => {
                if let Some(z) = b.zones.get(id) {
                    self.stroke(&closed(&z.outline), w + 0.5, c);
                    for q in &z.outline {
                        let r = Rect::from_center_size(self.at(*q), vec2(6.0, 6.0));
                        self.p.rect(r, 1, self.e.board, st, StrokeKind::Middle);
                    }
                }
            }
            Item::BoardShape(id) => {
                if let Some(d) = b.drawings.get(id) {
                    if let DrawingKind::Text { .. } = d.kind {
                        let v: Vec<_> = text_box(&d.kind).iter().map(|q| self.at(*q)).collect();
                        self.p.add(Shape::closed_line(v, st));
                    }
                    for v in lines(&d.kind) {
                        along(&v, d.width.0);
                    }
                }
            }
            _ => {}
        }
    }
    fn lock(&self, q: Pos2, c: Color32) {
        let body = Rect::from_center_size(q + vec2(0.0, 3.0), vec2(8.0, 6.0));
        self.p.rect_filled(body, 1, c);
        self.p.circle_stroke(q, 2.5, Stroke::new(1.5, c));
    }
    /// Around the parts being moved: what they are in line with, what they lie on and what they are too close to.
    pub fn moving(&self, b: &Board, s: &State) {
        if s.offset.is_none() {
            return;
        }
        for (a, z) in &s.guides {
            self.dashed(&[*a, *z], 1.0, self.e.selection);
        }
        let under = |id: &&FootprintId| !s.selected.contains(&Item::Footprint(**id));
        for f in (s.overlaps.iter().filter(under)).filter_map(|id| b.footprints.get(id)) {
            let (lo, hi) = fp_bounds(f);
            let r = Rect::from_two_pos(self.at(lo), self.at(hi));
            self.p.rect_filled(r, 0, self.e.drc.gamma_multiply(0.25));
            let line = Stroke::new(1.5, self.e.drc);
            self.p.rect_stroke(r, 0, line, StrokeKind::Inside);
        }
        for q in s.clashes.iter().filter_map(|f| f.at) {
            let line = Stroke::new(1.75, self.e.drc);
            self.p.circle_stroke(self.at(q), FINDING_R, line);
        }
    }
    /// Rings of a fixed size: easy to spot at every zoom, and the board shows through.
    fn findings(&self, s: &State) {
        let mut taken = HashSet::new();
        let mut marks = Vec::new();
        for (i, f) in s.findings.iter().enumerate() {
            let Some(q) = f.at.map(|q| self.at(q)) else {
                continue;
            };
            let on = s.finding == Some(i);
            // Many findings at one spot give one ring.
            let cell = ((q.x / FINDING_R) as i32, (q.y / FINDING_R) as i32);
            if self.visible(&[q], 16.0) && (taken.insert(cell) || on) {
                marks.push((q, on, f.severity == Severity::Error));
            }
        }
        // A crowd of large rings would hide the board; they grow again when the view is closer.
        let crowd = marks.len() > 60;
        for (q, on, error) in marks {
            let r = match (on, crowd) {
                (true, _) => FINDING_R * 1.8,
                (_, true) => 2.5,
                _ => FINDING_R,
            };
            if crowd && !on {
                self.p.circle_filled(q, r, self.e.drc);
                continue;
            }
            self.p
                .circle_stroke(q, r, Stroke::new(4.0, self.e.board.gamma_multiply(0.8)));
            self.p.circle_stroke(q, r, Stroke::new(1.75, self.e.drc));
            if error {
                // Four ticks: an error can be told from a warning without its color.
                for d in [
                    vec2(1.0, 0.0),
                    vec2(-1.0, 0.0),
                    vec2(0.0, 1.0),
                    vec2(0.0, -1.0),
                ] {
                    let line = [q + d * r, q + d * (r + 4.0)];
                    self.p.line_segment(line, Stroke::new(1.75, self.e.drc));
                }
            }
        }
    }
    /// The selection box: solid when it takes what is inside, dashed when it also takes what it touches.
    pub fn band(&self, from: Pos2, to: Pos2) {
        let r = Rect::from_two_pos(from, to);
        let c = self.e.selection;
        self.p.rect_filled(r, 0, c.gamma_multiply(0.12));
        let line = Stroke::new(1.0, c);
        if to.x < from.x {
            let v = [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
                r.left_top(),
            ];
            self.p.extend(Shape::dashed_line(&v, line, 5.0, 4.0));
        } else {
            self.p.rect_stroke(r, 0, line, StrokeKind::Inside);
        }
    }
    /// What the active tool has drawn so far.
    pub fn draft(&self, s: &State, inside: bool) {
        let accent = self.e.selection;
        let dot = |q: Pt| {
            self.p.circle_filled(self.at(q), 3.0, accent);
        };
        let to = s.cursor.filter(|_| inside);
        if let Some((d, by)) = s.stamp.as_ref().zip(to) {
            let mut b = Board::default();
            b.drawings.insert(ShapeId::default(), d.clone());
            let b = moved(&b, &[Item::BoardShape(ShapeId::default())], by);
            for d in b.drawings.values() {
                self.drawing(d, d.layer, None, self.color(d.layer).gamma_multiply(0.7));
            }
        }
        let Some(&first) = s.draft.first() else {
            return;
        };
        match s.tool.as_str() {
            "track" | "pair" => {
                let c = self.color(s.active);
                let path = to
                    .and_then(|_| s.track_path())
                    .unwrap_or_else(|| s.draft.clone());
                let w = if s.width.0 > 0 { s.width.0 } else { 200_000 };
                if s.tool == "pair" && s.preview.is_some() {
                    // Both tracks are on the board shown; this is their middle.
                    self.dashed(&path, 1.0, self.t.text);
                } else {
                    let c = if s.blocked.is_some() { self.e.drc } else { c };
                    self.path(&path, w, c.lerp_to_gamma(Color32::WHITE, 0.25));
                }
                if s.tool == "track"
                    && let Some((a, z, _)) = tools::target(s)
                {
                    self.dashed(&[a, z], 1.5, self.e.ratsnest);
                }
            }
            "measure" => {
                let Some(z) = s.draft.get(1).copied().or(to) else {
                    return dot(first);
                };
                let corner = Pt { x: z.x, y: first.y };
                self.dashed(&[first, corner, z], 1.0, self.t.text_dim);
                self.stroke(&[first, z], 1.5, accent);
                dot(first);
                dot(z);
            }
            "dimension" => {
                if s.draft.len() < s.ends()
                    && let Some(z) = to
                {
                    self.dashed(&[first, z], 1.0, accent);
                }
                s.draft.iter().for_each(|q| dot(*q));
                to.into_iter().for_each(dot);
            }
            "line" | "rect" | "circle" => {
                if let Some(k) = to.and_then(|q| tools::shape_of(&s.tool, first, q)) {
                    for v in lines(&k) {
                        self.stroke(&v, 1.5, accent);
                    }
                }
                dot(first);
            }
            _ => {
                let edge = s.edge(to);
                let mut v: Vec<Pt> = edge.iter().flat_map(seg_pts).collect();
                v.dedup();
                if v.is_empty() {
                    v.push(first);
                }
                if v.len() > 2 {
                    self.fill(&[closed(&v)], accent.gamma_multiply(0.12));
                    self.dashed(&[v[v.len() - 1], first], 1.0, accent);
                }
                self.stroke(&v, 1.5, accent);
                s.draft.iter().for_each(|q| dot(*q));
                // The first corner closes the area.
                self.p
                    .circle_stroke(self.at(first), 6.0, Stroke::new(1.0, accent));
            }
        }
    }
    pub fn hint(&self, q: Pos2, text: &[String]) {
        let font = FontId::proportional(Tokens::BODY - 1.0);
        let rows: Vec<_> = text
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let c = if i == 0 { self.t.text } else { self.t.text_dim };
                self.p.layout_no_wrap(l.clone(), font.clone(), c)
            })
            .collect();
        let w = rows.iter().map(|g| g.size().x).fold(0.0, f32::max);
        let h: f32 = rows.iter().map(|g| g.size().y + 2.0).sum();
        let size = vec2(w + 16.0, h + 6.0);
        let mut at = q + vec2(16.0, 18.0);
        if at.x + size.x > self.r.right() {
            at.x = q.x - 12.0 - size.x;
        }
        if at.y + size.y > self.r.bottom() {
            at.y = q.y - 12.0 - size.y;
        }
        let r = Rect::from_min_size(at, size);
        let line = Stroke::new(1.0, self.t.border);
        self.p
            .rect(r, Tokens::RADIUS, self.t.panel, line, StrokeKind::Inside);
        let mut y = at.y + 4.0;
        for g in rows {
            let step = g.size().y + 2.0;
            self.p.galley(pos2(at.x + 8.0, y), g, self.t.text);
            y += step;
        }
    }
}
/// The corners of a text on the board.
fn text_box(k: &DrawingKind) -> Vec<Pt> {
    let DrawingKind::Text {
        at,
        text,
        height,
        rot,
    } = k
    else {
        return Vec::new();
    };
    let w = (text.chars().count() as i64 * 6 - 2) * height.0 / 12 + height.0 / 4;
    let h = height.0 * 3 / 4;
    [(-w, -h), (w, -h), (w, h), (-w, h)]
        .map(|(x, y)| cc_geom::place(Pt::new(x, y), *at, *rot, false))
        .to_vec()
}
