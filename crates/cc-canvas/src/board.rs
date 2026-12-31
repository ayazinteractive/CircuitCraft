use crate::View;
use cc_geom::{dist, dist_pt_seg, in_ring, place};
use cc_look::{EdaTokens, Tokens};
use cc_model::*;
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Stroke};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

const SNAP: i64 = 100_000;
/// Above this many copper items the caller must supply `State::rats`.
const SMALL: usize = 1000;
pub type Rats = Arc<Vec<(NetName, Pt, Pt)>>;
#[derive(Clone, Debug, Default)]
pub struct State {
    pub view: View,
    pub selected: Vec<Item>,
    pub tool: String,
    pub active: LayerId,
    pub hidden: BTreeSet<LayerId>,
    pub draft: Vec<Pt>,
    pub findings: Vec<Finding>,
    pub fitted: bool,
    /// The ratsnest of the shown board. `None`: a small board computes its own, a large one draws none.
    pub rats: Option<Rats>,
    /// The nets picked for the "pair" tool.
    pub nets: Vec<NetName>,
    pub hide_grid: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Select(Option<Item>),
    Moved {
        footprint: FootprintId,
        to: Pt,
    },
    TrackDone {
        layer: LayerId,
        net: Option<NetName>,
        path: Vec<Pt>,
    },
    /// `path` is the centre line.
    PairDone {
        a: NetName,
        b: NetName,
        layer: LayerId,
        path: Vec<Pt>,
    },
    Via(Pt),
}
pub fn show(ui: &mut egui::Ui, p: &Project, s: &mut State) -> Vec<Event> {
    let mut out = Vec::new();
    let (resp, painter) = ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
    let r = resp.rect;
    let tok = Tokens::get(ui.ctx());
    painter.rect_filled(r, 0, tok.canvas);
    let Some(b) = &p.board else { return out };
    if !s.fitted && r.width() > 1.0 && r.height() > 1.0 {
        if let Some((lo, hi)) = extent(b) {
            s.view.fit(r, lo, hi);
        }
        s.fitted = true;
    }
    s.view.navigate(ui, &resp);
    let tol = 5.0 / s.view.scale;
    let cursor = resp
        .interact_pointer_pos()
        .or(resp.hover_pos())
        .map(|q| s.view.to_world(r, q));
    if s.tool != "track" && s.tool != "pair" {
        s.draft.clear();
    }
    if s.tool != "pair" {
        s.nets.clear();
    }

    let drag_id = resp.id.with("drag");
    let mut drag: Option<(FootprintId, Pt)> = ui.data(|d| d.get_temp(drag_id));
    let mut moved = None;
    match s.tool.as_str() {
        "track" => track_tool(ui, &resp, b, s, cursor, tol, &mut out),
        "pair" => pair_tool(ui, &resp, b, s, cursor, tol, &mut out),
        "tune" => {
            if let (true, Some(c)) = (resp.clicked(), cursor)
                && let Some((_, Some(n))) = copper_at(b, c, s.active, tol)
            {
                select(s, Some(Item::Net(n)), &mut out);
            }
        }
        "via" => {
            if let (true, Some(c)) = (resp.clicked(), cursor) {
                out.push(Event::Via(snap(c)));
            }
        }
        _ => {
            if resp.drag_started_by(egui::PointerButton::Primary) {
                drag = ui
                    .input(|i| i.pointer.press_origin())
                    .map(|q| s.view.to_world(r, q))
                    .and_then(|w| match hit(b, w, tol, s.active, &s.hidden) {
                        Some(Item::Footprint(id)) => {
                            let f = b.footprints.get(&id).filter(|f| !f.locked)?;
                            Some((id, f.at - w))
                        }
                        _ => None,
                    });
                if let Some((id, _)) = drag {
                    select(s, Some(Item::Footprint(id)), &mut out);
                }
            }
            if let (Some((id, off)), Some(c)) = (drag, cursor) {
                moved = Some((id, snap(c + off)));
            }
            if resp.drag_stopped_by(egui::PointerButton::Primary) {
                if let Some((id, to)) = moved
                    && b.footprints.get(&id).is_some_and(|f| f.at != to)
                {
                    out.push(Event::Moved { footprint: id, to });
                }
                drag = None;
            }
            if let (true, Some(c)) = (resp.clicked(), cursor) {
                select(s, hit(b, c, tol, s.active, &s.hidden), &mut out);
            }
        }
    }
    if ["track", "via", "pair", "tune"].contains(&s.tool.as_str()) {
        drag = None;
    }
    ui.data_mut(|d| match drag {
        Some(v) => {
            d.insert_temp(drag_id, v);
        }
        None => d.remove::<(FootprintId, Pt)>(drag_id),
    });

    let rats = match &s.rats {
        Some(v) => v.clone(),
        None if small(b) => rats(ui, resp.id.with("rats"), b),
        None => Rats::default(),
    };
    let d = Draw {
        p: painter,
        r,
        v: s.view,
        e: EdaTokens::get(ui.ctx()),
        t: tok,
    };
    d.board(b, s, moved, &rats);
    if let (Some(&last), Some(c)) = (s.draft.last(), cursor) {
        let mut path = s.draft.clone();
        let to = if s.tool == "pair" {
            snap(c)
        } else {
            snap_copper(b, c, s.active, tol)
        };
        path.extend(path45(last, to).into_iter().skip(1));
        d.path(&path, 200_000, d.copper(s.active));
    }
    out
}

fn select(s: &mut State, item: Option<Item>, out: &mut Vec<Event>) {
    s.selected = item.iter().cloned().collect();
    out.push(Event::Select(item));
}

fn track_tool(
    ui: &egui::Ui,
    resp: &egui::Response,
    b: &Board,
    s: &mut State,
    cursor: Option<Pt>,
    tol: f64,
    out: &mut Vec<Event>,
) {
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        s.draft.clear();
    }
    let (true, Some(c)) = (resp.clicked(), cursor) else {
        return;
    };
    let to = snap_copper(b, c, s.active, tol);
    let Some((&first, &last)) = s.draft.first().zip(s.draft.last()) else {
        if !resp.double_clicked() {
            s.draft.push(to);
        }
        return;
    };
    let net = copper_at(b, first, s.active, 0.0).and_then(|h| h.1);
    let mut done = resp.double_clicked();
    if !done {
        if let Some((_, other)) = copper_at(b, c, s.active, tol) {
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

/// Two clicks on copper pick the nets, further clicks draw the centre line, a double click ends it.
fn pair_tool(
    ui: &egui::Ui,
    resp: &egui::Response,
    b: &Board,
    s: &mut State,
    cursor: Option<Pt>,
    tol: f64,
    out: &mut Vec<Event>,
) {
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        s.draft.clear();
    }
    let (true, Some(c)) = (resp.clicked(), cursor) else {
        return;
    };
    let [a, z] = s.nets.as_slice() else {
        if let Some((_, Some(n))) = copper_at(b, c, s.active, tol)
            && !s.nets.contains(&n)
        {
            s.nets.push(n);
        }
        return;
    };
    let (a, z) = (a.clone(), z.clone());
    // The centre line runs between the two tracks, so it does not snap to copper.
    let to = snap(c);
    match s.draft.last() {
        Some(&last) => s.draft.extend(path45(last, to).into_iter().skip(1)),
        None if !resp.double_clicked() => s.draft.push(to),
        None => {}
    }
    if resp.double_clicked() && s.draft.len() > 1 {
        out.push(Event::PairDone {
            a,
            b: z,
            layer: s.active,
            path: std::mem::take(&mut s.draft),
        });
    }
}

/// Where an item is, to centre the view on it.
pub fn locate(b: &Board, item: &Item) -> Option<Pt> {
    match item {
        Item::Footprint(id) => b.footprints.get(id).map(|f| f.at),
        Item::Pad(id, n) => {
            let f = b.footprints.get(id)?;
            let pad = f.footprint.pads.iter().find(|q| q.number == *n)?;
            Some(to_board(f, pad.at))
        }
        Item::Track(id) => {
            let v = seg_pts(&b.tracks.get(id)?.seg);
            v.get(v.len() / 2).copied()
        }
        Item::Via(id) => b.vias.get(id).map(|v| v.at),
        Item::Zone(id) => b.zones.get(id)?.outline.first().copied(),
        Item::Net(n) => b.footprints.values().find_map(|f| {
            let pad = f
                .footprint
                .pads
                .iter()
                .find(|q| f.nets.get(&q.number) == Some(n))?;
            Some(to_board(f, pad.at))
        }),
        _ => None,
    }
}

fn snap(p: Pt) -> Pt {
    let f = |v: i64| (v + SNAP / 2).div_euclid(SNAP) * SNAP;
    Pt::new(f(p.x.0), f(p.y.0))
}
/// Snaps to the center of copper if there is any, otherwise to the grid.
fn snap_copper(b: &Board, p: Pt, layer: LayerId, tol: f64) -> Pt {
    copper_at(b, p, layer, tol).map_or_else(|| snap(p), |h| h.0)
}
/// The 45° segment first, then the straight one.
fn path45(a: Pt, b: Pt) -> Vec<Pt> {
    let (dx, dy) = (b.x.0 - a.x.0, b.y.0 - a.y.0);
    let m = dx.abs().min(dy.abs());
    let mut v = vec![a, a + Pt::new(dx.signum() * m, dy.signum() * m), b];
    v.dedup();
    v
}
fn flip(l: LayerId, back: bool) -> LayerId {
    match (back, l) {
        (true, F_CU) => B_CU,
        (true, B_CU) => F_CU,
        (true, F_SILK) => B_SILK,
        (true, B_SILK) => F_SILK,
        (true, F_MASK) => B_MASK,
        (true, B_MASK) => F_MASK,
        _ => l,
    }
}
fn on_layer(f: &Placed, pad: &Pad, l: LayerId) -> bool {
    pad.drill.is_some() || pad.layers.iter().any(|&x| flip(x, f.back) == l)
}
fn to_board(f: &Placed, q: Pt) -> Pt {
    place(q, f.at, f.rot, f.back)
}
/// Rounded rectangle; circle and oval are the case with the largest radius.
fn ring(size: Pt, radius: i64) -> Vec<Pt> {
    let (w, h) = (size.x.0 as f64 / 2.0, size.y.0 as f64 / 2.0);
    let rad = (radius as f64).clamp(0.0, w.min(h).max(0.0));
    let steps = if rad > 0.0 { 6 } else { 0 };
    let mut v = Vec::new();
    for (i, (sx, sy)) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
        .into_iter()
        .enumerate()
    {
        for k in 0..=steps {
            let a = (i as f64 + f64::from(k) / 6.0) * std::f64::consts::FRAC_PI_2;
            v.push(Pt::new(
                (sx * (w - rad) + rad * a.cos()).round() as i64,
                (sy * (h - rad) + rad * a.sin()).round() as i64,
            ));
        }
    }
    v.dedup();
    v
}
/// Text angle on the board; a half turn is added where it would be upside down, as in the Gerber output.
fn text_rot(f: &Placed, rot: Angle) -> i32 {
    let turn = i64::from(rot.0) * if f.back { -1 } else { 1 };
    let r = (i64::from(f.rot.0) + turn).rem_euclid(360_000) as i32;
    if (90_001..=270_000).contains(&r) {
        r - 180_000
    } else {
        r
    }
}
fn pad_ring(f: &Placed, pad: &Pad) -> Vec<Pt> {
    let v = match &pad.shape {
        PadShape::Rect => ring(pad.size, 0),
        PadShape::RoundRect { radius } => ring(pad.size, radius.0),
        PadShape::Round | PadShape::Oval => ring(pad.size, i64::MAX),
        PadShape::Polygon(v) => v.clone(),
    };
    v.into_iter()
        .map(|q| to_board(f, place(q, pad.at, pad.rot, false)))
        .collect()
}
fn seg_pts(s: &Seg) -> Vec<Pt> {
    let (a, m, b) = match *s {
        Seg::Line { a, b } => return vec![a, b],
        Seg::Arc { a, mid, b } => (a, mid, b),
    };
    let f = |q: Pt| ((q.x.0 - a.x.0) as f64, (q.y.0 - a.y.0) as f64);
    let ((mx, my), (bx, by)) = (f(m), f(b));
    let det = 2.0 * (mx * by - my * bx);
    if det == 0.0 {
        return vec![a, m, b];
    }
    let (m2, b2) = (mx * mx + my * my, bx * bx + by * by);
    let (cx, cy) = ((by * m2 - my * b2) / det, (mx * b2 - bx * m2) / det);
    let (rad, start) = (cx.hypot(cy), (-cy).atan2(-cx));
    let tau = std::f64::consts::TAU;
    let mut sweep = ((by - cy).atan2(bx - cx) - start).rem_euclid(tau);
    if det < 0.0 {
        sweep -= tau;
    }
    (0..=24)
        .map(|i| match i {
            0 => a,
            24 => b,
            _ => {
                let t = start + sweep * f64::from(i) / 24.0;
                a + Pt::new(
                    (cx + rad * t.cos()).round() as i64,
                    (cy + rad * t.sin()).round() as i64,
                )
            }
        })
        .collect()
}
/// The drawing's lines; empty for text.
fn lines(k: &DrawingKind) -> Vec<Vec<Pt>> {
    let close = |v: &Vec<Pt>| v.iter().chain(v.first()).copied().collect::<Vec<_>>();
    match k {
        DrawingKind::Seg(s) => vec![seg_pts(s)],
        DrawingKind::Circle { c, r } => {
            let v = ring(Pt::new(r.0 * 2, r.0 * 2), r.0);
            vec![close(&v.into_iter().map(|q| q + *c).collect())]
        }
        DrawingKind::Poly(p) => std::iter::once(&p.outer)
            .chain(&p.holes)
            .map(close)
            .collect(),
        DrawingKind::Text { .. } => Vec::new(),
    }
}
fn bounds(pts: impl IntoIterator<Item = Pt>) -> Option<(Pt, Pt)> {
    pts.into_iter().fold(None, |acc, q| {
        let (lo, hi) = acc.unwrap_or((q, q));
        Some((
            Pt {
                x: lo.x.min(q.x),
                y: lo.y.min(q.y),
            },
            Pt {
                x: hi.x.max(q.x),
                y: hi.y.max(q.y),
            },
        ))
    })
}
fn fp_bounds(f: &Placed) -> (Pt, Pt) {
    let pads = f.footprint.pads.iter().flat_map(|q| pad_ring(f, q));
    let art = f
        .footprint
        .drawings
        .iter()
        .flat_map(|d| lines(&d.kind).concat())
        .map(|q| to_board(f, q));
    bounds(pads.chain(art)).unwrap_or((f.at, f.at))
}
fn extent(b: &Board) -> Option<(Pt, Pt)> {
    let edge = b.outline.iter().flat_map(|d| lines(&d.kind).concat());
    let fps = b.footprints.values().flat_map(|f| {
        let (lo, hi) = fp_bounds(f);
        [lo, hi]
    });
    let tracks = b.tracks.values().flat_map(|t| seg_pts(&t.seg));
    bounds(edge.chain(fps).chain(tracks))
}
fn near_path(p: Pt, v: &[Pt], d: f64) -> bool {
    v.windows(2).any(|w| dist_pt_seg(p, w[0], w[1]) <= d)
}
fn in_pad(p: Pt, r: &[Pt], tol: f64) -> bool {
    in_ring(p, r) || (0..r.len()).any(|i| dist_pt_seg(p, r[i], r[(i + 1) % r.len()]) <= tol)
}
/// Copper on the layer: its connection point and net.
fn copper_at(b: &Board, p: Pt, l: LayerId, tol: f64) -> Option<(Pt, Option<NetName>)> {
    for f in b.footprints.values() {
        for pad in f.footprint.pads.iter().filter(|q| on_layer(f, q, l)) {
            if in_pad(p, &pad_ring(f, pad), tol) {
                return Some((to_board(f, pad.at), f.nets.get(&pad.number).cloned()));
            }
        }
    }
    if let Some(v) = b
        .vias
        .values()
        .find(|v| spans(v, l) && dist(v.at, p) <= v.size.0 as f64 / 2.0 + tol)
    {
        return Some((v.at, v.net.clone()));
    }
    b.tracks.values().filter(|t| t.layer == l).find_map(|t| {
        let v = seg_pts(&t.seg);
        let end = v
            .iter()
            .find(|&&q| dist(p, q) <= t.width.0 as f64 / 2.0 + tol)
            .copied();
        end.map(|q| (q, t.net.clone()))
    })
}
fn closed(v: &[Pt]) -> Vec<Pt> {
    v.iter().chain(v.first()).copied().collect()
}
fn spans(v: &Via, l: LayerId) -> bool {
    v.from.min(v.to) <= l && l <= v.from.max(v.to)
}
fn hit(b: &Board, p: Pt, tol: f64, active: LayerId, hidden: &BTreeSet<LayerId>) -> Option<Item> {
    let shown = |f: &Placed, q: &Pad| {
        [F_CU, B_CU]
            .iter()
            .any(|l| !hidden.contains(l) && on_layer(f, q, *l))
    };
    let pad = b.footprints.iter().find(|(_, f)| {
        f.footprint
            .pads
            .iter()
            .any(|q| shown(f, q) && in_pad(p, &pad_ring(f, q), 0.0))
    });
    if let Some((id, _)) = pad {
        return Some(Item::Footprint(*id));
    }
    let via = b
        .vias
        .iter()
        .find(|(_, v)| dist(v.at, p) <= v.size.0 as f64 / 2.0 + tol);
    if let Some((id, _)) = via {
        return Some(Item::Via(*id));
    }
    let track = b
        .tracks
        .iter()
        .filter(|(_, t)| {
            !hidden.contains(&t.layer)
                && near_path(p, &seg_pts(&t.seg), t.width.0 as f64 / 2.0 + tol)
        })
        .min_by_key(|(_, t)| t.layer != active);
    if let Some((id, _)) = track {
        return Some(Item::Track(*id));
    }
    let zone = b.zones.iter().find(|(_, z)| {
        z.layers.iter().any(|l| !hidden.contains(l)) && near_path(p, &closed(&z.outline), tol)
    });
    if let Some((id, _)) = zone {
        return Some(Item::Zone(*id));
    }
    b.footprints
        .iter()
        .map(|(id, f)| (id, fp_bounds(f)))
        .filter(|(_, (lo, hi))| p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y)
        .min_by_key(|(_, (lo, hi))| i128::from(hi.x.0 - lo.x.0) * i128::from(hi.y.0 - lo.y.0))
        .map(|(id, _)| Item::Footprint(*id))
}
fn small(b: &Board) -> bool {
    let pads = b.footprints.values().map(|f| f.footprint.pads.len());
    let fills = b.zones.values().flat_map(|z| z.fill.values().flatten());
    let corners = fills.map(|p| p.outer.len() + p.holes.iter().map(Vec::len).sum::<usize>());
    b.tracks.len() + b.vias.len() + pads.chain(corners).sum::<usize>() <= SMALL
}
/// Returns the cached result until the hash of the copper-related fields changes.
fn rats(ui: &egui::Ui, id: egui::Id, b: &Board) -> Rats {
    let mut h = std::hash::DefaultHasher::new();
    for (k, f) in &b.footprints {
        (k, f.at, f.rot, f.back, &f.nets, f.footprint.pads.len()).hash(&mut h);
    }
    for (k, t) in &b.tracks {
        (k, &t.net, t.layer, seg_pts(&t.seg)).hash(&mut h);
    }
    for (k, v) in &b.vias {
        (k, &v.net, v.at).hash(&mut h);
    }
    for (k, z) in &b.zones {
        (k, &z.net, z.filled_at, z.fill.len()).hash(&mut h);
    }
    let key = h.finish();
    if let Some((k, v)) = ui.data(|d| d.get_temp::<(u64, Rats)>(id))
        && k == key
    {
        return v;
    }
    let v: Rats = Arc::new(cc_net::ratsnest(b));
    ui.data_mut(|d| d.insert_temp(id, (key, v.clone())));
    v
}

struct Draw {
    p: Painter,
    r: Rect,
    v: View,
    e: EdaTokens,
    t: Tokens,
}
impl Draw {
    fn at(&self, q: Pt) -> Pos2 {
        self.v.to_screen(self.r, q)
    }
    fn px(&self, nm: i64) -> f32 {
        (nm as f64 * self.v.scale) as f32
    }
    fn copper(&self, l: LayerId) -> Color32 {
        match l {
            F_CU => self.e.f_cu,
            B_CU => self.e.b_cu,
            LayerId(n) => self.e.inner[(usize::from(n) + 5) % 6],
        }
    }
    fn visible(&self, pts: &[Pos2], pad: f32) -> bool {
        Rect::from_points(pts).expand(pad).intersects(self.r)
    }
    fn path(&self, pts: &[Pt], width: i64, c: Color32) {
        let v: Vec<_> = pts.iter().map(|q| self.at(*q)).collect();
        let w = self.px(width).max(1.0);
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
    /// Even-odd scanline fill, for concave areas and areas with holes.
    fn fill(&self, rings: &[Vec<Pt>], c: Color32) {
        let (top, rows) = (self.r.top(), self.r.height().ceil().max(0.0) as usize);
        let mut xs = vec![Vec::new(); rows];
        for w in rings.iter().flat_map(|v| v.windows(2)) {
            let (a, b) = (self.at(w[0]), self.at(w[1]));
            let (a, b) = if a.y <= b.y { (a, b) } else { (b, a) };
            let row = |y: f32| ((y - top - 0.5).ceil().max(0.0) as usize).min(rows);
            for (i, x) in xs.iter_mut().enumerate().take(row(b.y)).skip(row(a.y)) {
                let y = top + i as f32 + 0.5;
                x.push(a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y));
            }
        }
        let mut mesh = egui::Mesh::default();
        for (i, x) in xs.iter_mut().enumerate() {
            x.sort_by(f32::total_cmp);
            let y = top + i as f32;
            for s in x.as_chunks::<2>().0 {
                let (l, r) = (s[0].max(self.r.left()), s[1].min(self.r.right()));
                if l < r {
                    let q = Rect::from_min_max(Pos2::new(l, y), Pos2::new(r, y + 1.0));
                    mesh.add_colored_rect(q, c);
                }
            }
        }
        self.p.add(mesh);
    }
    fn grid(&self) {
        let mut step = 100_000_i64;
        while self.px(step) < 8.0 {
            step *= 10;
        }
        let (lo, hi) = (
            self.v.to_world(self.r, self.r.min),
            self.v.to_world(self.r, self.r.max),
        );
        let color = |i: i64| {
            if i % 10 == 0 {
                self.t.grid_major
            } else {
                self.t.grid
            }
        };
        for i in lo.x.0.div_euclid(step)..=hi.x.0.div_euclid(step) {
            let x = self.at(Pt::new(i * step, 0)).x;
            self.p
                .vline(x, self.r.y_range(), Stroke::new(1.0, color(i)));
        }
        for i in lo.y.0.div_euclid(step)..=hi.y.0.div_euclid(step) {
            let y = self.at(Pt::new(0, i * step)).y;
            self.p
                .hline(self.r.x_range(), y, Stroke::new(1.0, color(i)));
        }
    }
    /// `rot` is counterclockwise, like everywhere in the model.
    fn text(&self, at: Pt, s: &str, height: i64, rot: i32, c: Color32) {
        let (q, h) = (self.at(at), self.px(height).min(200.0));
        if h >= 4.0 && self.r.expand(h * s.len() as f32).contains(q) {
            let font = FontId::proportional(h);
            let galley = self.p.layout_no_wrap(s.to_owned(), font, c);
            let pos = q - galley.rect.center().to_vec2();
            let turn = -(rot as f32 / 1000.0).to_radians();
            let shape = egui::epaint::TextShape::new(pos, galley, c);
            self.p
                .add(shape.with_angle_and_anchor(turn, Align2::CENTER_CENTER));
        }
    }
    fn drawing(&self, d: &Drawing, l: LayerId, f: Option<&Placed>) {
        let map = |q: Pt| f.map_or(q, |f| to_board(f, q));
        let c = match l {
            F_SILK => self.e.silk,
            B_SILK => self.e.silk.lerp_to_gamma(self.e.board, 0.5),
            F_MASK | B_MASK => self.e.mask,
            EDGE => self.e.edge,
            LayerId(n) if n <= 31 => self.copper(l),
            _ => self.t.text_dim,
        };
        for v in lines(&d.kind) {
            let v: Vec<_> = v.into_iter().map(map).collect();
            self.path(&v, d.width.0, c);
        }
        if let DrawingKind::Text {
            at,
            text,
            height,
            rot,
        } = &d.kind
        {
            let rot = f.map_or(rot.0, |f| text_rot(f, *rot));
            self.text(map(*at), text, height.0, rot, c);
        }
    }
    fn pad(&self, f: &Placed, pad: &Pad, c: Color32) {
        let r = pad_ring(f, pad);
        let v: Vec<_> = r.iter().map(|q| self.at(*q)).collect();
        if v.len() < 3 || !self.visible(&v, 0.0) {
            return;
        }
        if matches!(pad.shape, PadShape::Polygon(_)) {
            let closed = r.iter().chain(r.first()).copied().collect();
            self.fill(&[closed], c);
        } else {
            self.p.add(egui::Shape::convex_polygon(v, c, Stroke::NONE));
        }
    }
    fn board(&self, b: &Board, s: &State, moved: Option<(FootprintId, Pt)>, rats: &Rats) {
        let vis = |l: LayerId| !s.hidden.contains(&l);
        let edge: Vec<_> = b.outline.iter().flat_map(|d| lines(&d.kind)).collect();
        self.fill(&edge, self.e.board);
        if !s.hide_grid {
            self.grid();
        }
        let fps: Vec<(FootprintId, Cow<Placed>)> = b
            .footprints
            .iter()
            .map(|(id, f)| {
                let mut f = Cow::Borrowed(f);
                if let Some((_, to)) = moved.filter(|m| m.0 == *id) {
                    f.to_mut().at = to;
                }
                (*id, f)
            })
            .filter(|(_, f)| {
                let (lo, hi) = fp_bounds(f);
                self.visible(&[self.at(lo), self.at(hi)], 40.0)
            })
            .collect();

        let mut layers: BTreeSet<LayerId> = [F_CU, B_CU, s.active].into();
        layers.extend(b.tracks.values().map(|t| t.layer));
        layers.extend(b.zones.values().flat_map(|z| z.layers.iter().copied()));
        layers.retain(|l| l.0 <= B_CU.0 && vis(*l));
        let mut layers: Vec<_> = layers.into_iter().rev().collect();
        layers.sort_by_key(|l| *l == s.active);
        for l in layers {
            let dim = if l == s.active { 0.0 } else { 0.45 };
            let c = self.copper(l).lerp_to_gamma(self.e.board, dim);
            for z in b.zones.values().filter(|z| z.layers.contains(&l)) {
                // A stale fill is drawn faded.
                let alpha = if z.filled_at.is_some() { 0.35 } else { 0.1 };
                for poly in z.fill.get(&l).into_iter().flatten() {
                    let v = lines(&DrawingKind::Poly(poly.clone()));
                    self.fill(&v, c.gamma_multiply(alpha));
                }
                let v = lines(&DrawingKind::Poly(Poly {
                    outer: z.outline.clone(),
                    holes: Vec::new(),
                }));
                self.path(&v.concat(), 0, c);
            }
            for t in b.tracks.values().filter(|t| t.layer == l) {
                self.path(&seg_pts(&t.seg), t.width.0, c);
            }
            for (_, f) in &fps {
                for q in f.footprint.pads.iter().filter(|q| q.drill.is_none()) {
                    if on_layer(f, q, l) {
                        self.pad(f, q, c);
                    }
                }
            }
        }
        for (_, f) in &fps {
            for q in &f.footprint.pads {
                let Some(d) = &q.drill else { continue };
                if vis(F_CU) || vis(B_CU) {
                    self.pad(f, q, self.e.pad);
                    let mut hole = q.clone();
                    hole.size = d.size;
                    hole.shape = PadShape::Oval;
                    self.pad(f, &hole, self.t.canvas);
                }
            }
        }
        for v in b.vias.values().filter(|v| vis(v.from) || vis(v.to)) {
            let q = self.at(v.at);
            if self.visible(&[q], self.px(v.size.0)) {
                self.p.circle_filled(q, self.px(v.size.0) / 2.0, self.e.via);
                self.p
                    .circle_filled(q, self.px(v.drill.0) / 2.0, self.t.canvas);
            }
        }
        for (_, f) in &fps {
            for d in &f.footprint.drawings {
                let l = flip(d.layer, f.back);
                if vis(l) {
                    self.drawing(d, l, Some(f));
                }
            }
            if vis(if f.back { B_SILK } else { F_SILK }) {
                let (lo, hi) = fp_bounds(f);
                let at = Pt::new((lo.x.0 + hi.x.0) / 2, lo.y.0 - 800_000);
                self.text(at, &f.designator, 1_000_000, 0, self.e.silk);
            }
        }
        for d in b.drawings.values().filter(|d| vis(d.layer)) {
            self.drawing(d, d.layer, None);
        }
        if vis(EDGE) {
            for v in &edge {
                self.path(v, 100_000, self.e.edge);
            }
        }
        for (_, a, z) in rats.iter() {
            let v = [self.at(*a), self.at(*z)];
            if self.visible(&v, 1.0) {
                let c = self.e.ratsnest.gamma_multiply(0.6);
                self.p.line_segment(v, Stroke::new(1.0, c));
            }
        }
        for item in &s.selected {
            self.selection(b, &fps, item);
        }
        for q in s.findings.iter().filter_map(|f| f.at) {
            let q = self.at(q);
            if self.visible(&[q], 8.0) {
                let st = Stroke::new(2.0, self.e.drc);
                self.p.circle_stroke(q, 7.0, st);
                for d in [egui::vec2(4.0, 4.0), egui::vec2(4.0, -4.0)] {
                    self.p.line_segment([q - d, q + d], st);
                }
            }
        }
    }
    fn selection(&self, b: &Board, fps: &[(FootprintId, Cow<Placed>)], item: &Item) {
        let c = self.e.selection;
        let st = Stroke::new(2.0, c);
        match item {
            Item::Footprint(id) | Item::Pad(id, _) => {
                if let Some((_, f)) = fps.iter().find(|(k, _)| k == id) {
                    let (lo, hi) = fp_bounds(f);
                    let r = Rect::from_two_pos(self.at(lo), self.at(hi)).expand(4.0);
                    self.p.rect_stroke(r, 0, st, egui::StrokeKind::Outside);
                }
            }
            Item::Track(id) => {
                if let Some(t) = b.tracks.get(id) {
                    self.path(&seg_pts(&t.seg), t.width.0, c);
                }
            }
            Item::Via(id) => {
                if let Some(v) = b.vias.get(id) {
                    self.p
                        .circle_stroke(self.at(v.at), self.px(v.size.0) / 2.0 + 2.0, st);
                }
            }
            Item::Net(n) => {
                for t in b.tracks.values().filter(|t| t.net.as_ref() == Some(n)) {
                    self.path(&seg_pts(&t.seg), t.width.0, c);
                }
            }
            Item::Zone(id) => {
                if let Some(z) = b.zones.get(id) {
                    let px = (3.0 / self.v.scale) as i64;
                    self.path(&closed(&z.outline), px, c);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn board(back: bool) -> Board {
        let pad = Pad {
            number: "1".into(),
            at: Pt::mm(2.0, 0.0),
            rot: Angle(0),
            size: Pt::mm(1.0, 0.5),
            shape: PadShape::Rect,
            drill: None,
            layers: vec![F_CU],
        };
        let f = Placed {
            symbol: None,
            designator: "R1".into(),
            footprint: Footprint {
                pads: vec![pad],
                ..Default::default()
            },
            at: Pt::mm(10.0, 10.0),
            rot: Angle(0),
            back,
            locked: false,
            nets: [("1".to_string(), NetName("A".into()))].into(),
        };
        let t = Track {
            net: None,
            layer: F_CU,
            width: Nm::mm(0.2),
            seg: Seg::Line {
                a: Pt::mm(0.0, 0.0),
                b: Pt::mm(5.0, 0.0),
            },
            locked: false,
        };
        Board {
            footprints: [(FootprintId(1), f)].into(),
            tracks: [(TrackId(2), t)].into(),
            ..Default::default()
        }
    }
    #[test]
    fn path_is_45_then_straight() {
        let v = path45(Pt::new(0, 0), Pt::new(10, -3));
        assert_eq!(v, [Pt::new(0, 0), Pt::new(3, -3), Pt::new(10, -3)]);
        assert_eq!(path45(Pt::new(0, 0), Pt::new(0, 5)).len(), 2);
        assert_eq!(path45(Pt::new(1, 1), Pt::new(1, 1)).len(), 1);
    }
    #[test]
    fn back_pad_is_mirrored_and_on_b_cu() {
        let net = |b: &Board, x, l| copper_at(b, Pt::mm(x, 10.0), l, 0.0).and_then(|h| h.1);
        let a = Some(NetName("A".into()));
        assert_eq!(net(&board(false), 12.0, F_CU), a);
        assert_eq!(net(&board(true), 8.0, B_CU), a);
        assert_eq!(net(&board(true), 8.0, F_CU), None);
        assert_eq!(net(&board(true), 12.0, B_CU), None);
    }
    #[test]
    fn hits_and_hidden_layers() {
        let (b, none) = (board(false), BTreeSet::new());
        let at = |x, y, h: &BTreeSet<_>| hit(&b, Pt::mm(x, y), 0.0, F_CU, h);
        assert_eq!(at(12.0, 10.0, &none), Some(Item::Footprint(FootprintId(1))));
        assert_eq!(at(2.0, 0.05, &none), Some(Item::Track(TrackId(2))));
        assert_eq!(at(2.0, 0.05, &[F_CU].into()), None);
        assert_eq!(at(30.0, 30.0, &none), None);
    }
    #[test]
    fn arc_passes_through_mid() {
        for y in [1.0, -1.0] {
            let (a, mid, b) = (Pt::mm(-1.0, 0.0), Pt::mm(0.0, y), Pt::mm(1.0, 0.0));
            let v = seg_pts(&Seg::Arc { a, mid, b });
            assert!(dist(v[12], mid) < 10.0, "{:?}", v[12]);
        }
    }
    fn frame(ctx: &egui::Context, p: &Project, s: &mut State, ev: Vec<egui::Event>) -> Vec<Event> {
        let mut out = Vec::new();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
            events: ev,
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| out.extend(show(ui, p, s)));
        full.textures_delta.clear();
        out
    }
    #[test]
    fn zone_outline_is_hit_but_not_its_inside() {
        let mut b = board(false);
        let c = |x, y| Pt::mm(x, y);
        let zone = Zone {
            net: None,
            layers: vec![B_CU],
            outline: vec![c(20., 0.), c(40., 0.), c(40., 20.), c(20., 20.)],
            priority: 0,
            keepout: false,
            fill: Default::default(),
            filled_at: None,
        };
        b.zones.insert(ZoneId(9), zone);
        let at = |x, y, h: &BTreeSet<_>| hit(&b, Pt::mm(x, y), 50_000.0, F_CU, h);
        // The closing edge counts too.
        assert_eq!(at(20.0, 10.0, &[].into()), Some(Item::Zone(ZoneId(9))));
        assert_eq!(at(30.0, 10.0, &[].into()), None);
        assert_eq!(at(20.0, 10.0, &[B_CU].into()), None);
        assert!(locate(&b, &Item::Zone(ZoneId(9))).is_some());
        assert_eq!(
            locate(&b, &Item::Net(NetName("A".into()))),
            Some(c(12., 10.))
        );
    }
    #[test]
    fn text_turns_with_its_part_and_stays_readable() {
        let mut f = board(false).footprints[&FootprintId(1)].clone();
        f.rot = Angle(90_000);
        assert_eq!(text_rot(&f, Angle(0)), 90_000);
        assert_eq!(text_rot(&f, Angle(90_000)), 0);
        f.back = true;
        assert_eq!(text_rot(&f, Angle(45_000)), 45_000);
    }
    #[test]
    fn rotated_text_is_drawn_rotated() {
        let mut b = board(false);
        let kind = DrawingKind::Text {
            at: Pt::mm(5.0, 5.0),
            text: "REV".into(),
            height: Nm::mm(2.0),
            rot: Angle(90_000),
        };
        let text = Drawing {
            layer: F_SILK,
            width: Nm(0),
            kind,
        };
        b.drawings.insert(ShapeId(1), text);
        let p = Project {
            board: Some(b),
            ..Default::default()
        };
        let (ctx, mut s) = (egui::Context::default(), State::default());
        frame(&ctx, &p, &mut s, vec![]);
        let mut out = ctx.run_ui(Default::default(), |ui| drop(show(ui, &p, &mut s)));
        out.textures_delta.clear();
        let angle = out.shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text() == "REV" => Some(t.angle),
            _ => None,
        });
        assert_eq!(angle, Some(-std::f32::consts::FRAC_PI_2));
    }
    fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }
    #[test]
    fn drag_moves_once_and_track_ends_on_same_net() {
        let mut b = board(false);
        let mut f = b.footprints[&FootprintId(1)].clone();
        f.at = Pt::mm(10.0, 16.0);
        b.footprints.insert(FootprintId(3), f);
        let p = Project {
            board: Some(b),
            ..Default::default()
        };
        let (ctx, mut s) = (egui::Context::default(), State::default());
        for _ in 0..2 {
            frame(&ctx, &p, &mut s, vec![]);
        }
        assert!(s.fitted);
        let r = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        // The Ui margin is symmetric, so the center is the same.
        let (a, z) = (
            s.view.to_screen(r, Pt::mm(12.0, 10.0)),
            s.view.to_screen(r, Pt::mm(12.0, 16.0)),
        );
        let to = a + egui::vec2(60.0, 0.0);
        let mut got = Vec::new();
        for ev in [
            vec![egui::Event::PointerMoved(a)],
            vec![button(a, true)],
            vec![egui::Event::PointerMoved(to)],
            vec![button(to, false)],
            vec![],
        ] {
            got.extend(frame(&ctx, &p, &mut s, ev));
        }
        let n = got
            .iter()
            .filter(|e| matches!(e, Event::Moved { .. }))
            .count();
        assert_eq!(n, 1, "{got:?}");
        s.tool = "track".into();
        got.clear();
        for q in [a, z] {
            for ev in [
                vec![egui::Event::PointerMoved(q)],
                vec![button(q, true)],
                vec![button(q, false)],
            ] {
                got.extend(frame(&ctx, &p, &mut s, ev));
            }
        }
        assert_eq!(
            got,
            [Event::TrackDone {
                layer: F_CU,
                net: Some(NetName("A".into())),
                path: vec![Pt::mm(12.0, 10.0), Pt::mm(12.0, 16.0)],
            }]
        );
    }
    #[test]
    fn pair_picks_two_nets_then_draws_the_centre_line() {
        let mut b = board(false);
        let mut f = b.footprints[&FootprintId(1)].clone();
        f.at = Pt::mm(10.0, 16.0);
        f.nets.insert("1".into(), NetName("B".into()));
        b.footprints.insert(FootprintId(3), f);
        let p = Project {
            board: Some(b),
            ..Default::default()
        };
        let (ctx, mut s) = (egui::Context::default(), State::default());
        frame(&ctx, &p, &mut s, vec![]);
        s.tool = "pair".into();
        let r = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut got = Vec::new();
        let line = [Pt::mm(12.0, 13.0), Pt::mm(6.0, 13.0)];
        for (at, clicks) in [
            (Pt::mm(12.0, 10.0), 1),
            (Pt::mm(12.0, 16.0), 1),
            (line[0], 1),
            (line[1], 2),
        ] {
            let q = s.view.to_screen(r, at);
            // Long enough that clicks on different points do not count as one double click.
            for _ in 0..30 {
                got.extend(frame(&ctx, &p, &mut s, vec![egui::Event::PointerMoved(q)]));
            }
            for _ in 0..clicks {
                got.extend(frame(&ctx, &p, &mut s, vec![button(q, true)]));
                got.extend(frame(&ctx, &p, &mut s, vec![button(q, false)]));
            }
        }
        let [Event::PairDone { a, b, layer, path }] = got.as_slice() else {
            panic!("{got:?}");
        };
        assert_eq!((a.0.as_str(), b.0.as_str(), *layer), ("A", "B", F_CU));
        assert_eq!(path, &line);
    }
    /// Run with `--release -- --ignored --nocapture`; prints ms per frame, tessellation included.
    #[test]
    #[ignore = "timing"]
    fn frame_time_with_20000_tracks() {
        let p = big();
        let (ctx, mut s) = (egui::Context::default(), State::default());
        for (name, zoom) in [("whole board", 1.0), ("zoom 4", 4.0), ("zoom 20", 20.0)] {
            s.fitted = false;
            s.rats = Some(Rats::default());
            let run = |s: &mut State| {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1440.0, 900.0))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| drop(show(ui, &p, s)));
                out.textures_delta.clear();
                ctx.tessellate(out.shapes, out.pixels_per_point).len()
            };
            run(&mut s);
            s.view.scale *= zoom;
            run(&mut s);
            let t = std::time::Instant::now();
            for _ in 0..50 {
                run(&mut s);
            }
            println!("{name}: {:.2} ms", t.elapsed().as_secs_f64() * 20.0);
        }
    }
    /// 20,000 track segments on two layers and 500 footprints of 8 pads.
    fn big() -> Project {
        let mut b = board(false);
        let mut part = b.footprints[&FootprintId(1)].clone();
        let pad = part.footprint.pads[0].clone();
        part.footprint.pads = (0..8)
            .map(|i| Pad {
                number: i.to_string(),
                at: Pt::mm(f64::from(i % 4), f64::from(i / 4) * 3.0),
                ..pad.clone()
            })
            .collect();
        for i in 0..500_u32 {
            part.at = Pt::mm(f64::from(i % 25) * 8.0, f64::from(i / 25) * 10.0);
            b.footprints
                .insert(FootprintId(u128::from(i)), part.clone());
        }
        for i in 0..20_000_u32 {
            let a = Pt::mm(f64::from(i % 200), f64::from(i / 200) * 2.0);
            let t = Track {
                net: Some(NetName(format!("N{}", i / 20))),
                layer: if i % 2 == 0 { F_CU } else { B_CU },
                width: Nm::mm(0.2),
                seg: Seg::Line {
                    a,
                    b: a + Pt::mm(0.9, 0.5),
                },
                locked: false,
            };
            b.tracks.insert(TrackId(u128::from(i)), t);
        }
        Project {
            board: Some(b),
            ..Default::default()
        }
    }
}
