//! 3D picture of the board, drawn on the graphics card or, without one, on the CPU into a texture.
mod bodies;
mod gpu;
mod hand;
mod models;
#[cfg(test)]
mod pictures;
mod raster;
mod scene;
use cc_look::{EdaTokens, Tokens};
pub use cc_model::MaskColor;
use cc_model::{FootprintId, Project};
use egui::{Align2, Color32, FontId, PointerButton, Pos2, Rect, Stroke, Vec2, vec2};
use egui_wgpu::{RenderState, wgpu};
pub use hand::Report;
pub use models::Locate;
use raster::{COPPER, Camera, Colors, OPEN, SILK};
use scene::{Bodies, Scene, Shown};
use std::collections::BTreeSet;
use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::{Arc, Mutex};

/// Colors of the solder mask; the silkscreen follows. Real materials, so the same in both themes.
pub const MASKS: [(MaskColor, &str); 5] = [
    (MaskColor::Green, "Green"),
    (MaskColor::Black, "Black"),
    (MaskColor::White, "White"),
    (MaskColor::Blue, "Blue"),
    (MaskColor::Red, "Red"),
];
/// Over laminate, and over copper.
fn mask_pair(mask: MaskColor) -> [Color32; 2] {
    let c = Color32::from_rgb;
    match mask {
        MaskColor::Green => [c(24, 84, 54), c(40, 116, 74)],
        MaskColor::Black => [c(30, 31, 34), c(52, 53, 57)],
        MaskColor::White => [c(226, 227, 224), c(203, 205, 202)],
        MaskColor::Blue => [c(24, 58, 118), c(42, 86, 156)],
        MaskColor::Red => [c(134, 30, 34), c(170, 48, 48)],
    }
}

/// The note about areas that are not drawn because their fill is out of date.
pub const STALE: &str = "Zone fill is stale";
/// The note while files of real bodies are read.
pub const LOADING: &str = "Loading 3D models";
/// The note about parts whose real body is not installed or not readable.
pub const MISSING: &str = "Some 3D models are missing, simple shapes are shown";
/// From this many pixels per mm on, bodies are read with more detail.
const CLOSE: f32 = 12.0;
const TEXELS: (usize, usize) = (1024, 4096);

#[derive(Clone)]
pub struct State {
    /// Radians. Yaw 0 and pitch 0 look at the front from straight above.
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub show_parts: bool,
    /// Also the parts that are not fitted.
    pub show_absent: bool,
    /// Parts without a body, because they are not fitted.
    pub absent: BTreeSet<FootprintId>,
    /// The point of the view plane (mm, y up) in the middle of the picture.
    pub pan: [f32; 2],
    /// Fit the picture into the view on the next frame.
    pub fit: bool,
    /// Fit the selected parts into the view on the next frame.
    pub fit_selected: bool,
    pub mask: MaskColor,
    /// Tin on the pads instead of gold.
    pub tin: bool,
    /// Parts drawn in the accent color.
    pub selected: Vec<FootprintId>,
    /// What was clicked since the last look: a part, or something else.
    pub clicked: Option<Option<FootprintId>>,
    /// Parts that are not drawn.
    pub hidden: BTreeSet<FootprintId>,
    /// The measuring tool: a click sets a point.
    pub measure: bool,
    /// Up to two points, mm from the middle of the board.
    pub points: Vec<[f32; 3]>,
    /// Heights and collisions; empty while models are read.
    pub report: Report,
    /// The graphics card of the window; without it the picture is drawn on the CPU.
    pub gpu: Option<RenderState>,
    /// See the inner copper through the laminate.
    pub transparent: bool,
    /// What the picture does not show, for the status bar.
    pub notes: Vec<&'static str>,
    /// Width, height and thickness of the board in mm; zero without a board.
    pub size: [f32; 3],
    /// Finds the file of a 3D model; without it only simple shapes are drawn.
    pub locate: Option<Locate>,
    cache: Cache,
}
impl Default for State {
    fn default() -> Self {
        State {
            yaw: 0.5,
            pitch: 0.9,
            zoom: 1.0,
            show_parts: true,
            show_absent: false,
            absent: BTreeSet::new(),
            pan: [0.0; 2],
            fit: true,
            fit_selected: false,
            mask: MaskColor::default(),
            tin: false,
            selected: Vec::new(),
            clicked: None,
            hidden: BTreeSet::new(),
            measure: false,
            points: Vec::new(),
            report: Report::default(),
            gpu: None,
            transparent: false,
            notes: Vec::new(),
            size: [0.0; 3],
            locate: None,
            cache: Cache::default(),
        }
    }
}
impl State {
    /// The last picture drawn on the graphics card, to read it back in tests.
    pub fn picture(&self) -> Option<wgpu::Texture> {
        let gpu = self.cache.gpu.as_ref()?;
        let gpu = gpu.lock().unwrap_or_else(|e| e.into_inner());
        gpu.image().cloned()
    }
    /// Looks from this direction and fits the board.
    pub fn look(&mut self, yaw: f32, pitch: f32) {
        (self.yaw, self.pitch, self.fit) = (yaw, pitch, true);
    }
}
#[derive(Clone, Copy, PartialEq)]
struct Key {
    cam: Camera,
    colors: Colors,
    size: [usize; 2],
    ss: usize,
}
/// What was picked from the bodies: which were hidden, which selected, and in which color.
type Choice = (Option<BTreeSet<FootprintId>>, Vec<FootprintId>, Color32);
#[derive(Clone, Default)]
struct Cache {
    /// Holding the project keeps its address unique, so comparing pointers is safe.
    scene: Option<(Arc<Project>, usize, Arc<Scene>)>,
    /// The parts, the version of the models and the tolerance they were built with.
    bodies: Option<(u64, f64, Arc<Bodies>)>,
    shown: Option<(Choice, Arc<Shown>)>,
    /// The texture drawn on the CPU; `None` if the picture is on the graphics card.
    frame: Option<(Key, Option<egui::TextureHandle>, egui::TextureId)>,
    gpu: Option<Arc<Mutex<gpu::Gpu>>>,
    /// This card failed; it is not asked again.
    refused: Option<wgpu::Device>,
    /// The view when the whole board was last fitted into it.
    fitted: Option<(f32, f32, f32, [f32; 2])>,
    /// The point that stays in place while the view turns.
    pivot: Option<[f32; 3]>,
}

fn colors(e: &EdaTokens, mask: MaskColor, tin: bool, transparent: bool) -> Colors {
    const LAMINATE: Color32 = Color32::from_rgb(150, 138, 98);
    let finish = if tin {
        Color32::from_rgb(196, 199, 203)
    } else {
        Color32::from_rgb(212, 180, 104)
    };
    let [mut bare, copper] = mask_pair(mask);
    if transparent {
        // As a tint a dark mask would vanish on a dark background.
        bare = copper.lerp_to_gamma(Color32::WHITE, 0.25);
    }
    let silk = if mask == MaskColor::White {
        Color32::from_rgb(40, 42, 46)
    } else {
        Color32::from_rgb(236, 237, 234)
    };
    Colors {
        face: std::array::from_fn(|i| {
            let on = |flag: u8| i & usize::from(flag) != 0;
            match () {
                () if on(SILK) => silk,
                () if on(OPEN) && on(COPPER) => finish,
                () if on(OPEN) => LAMINATE,
                () if on(COPPER) => copper,
                () => bare,
            }
        }),
        laminate: LAMINATE,
        metal: finish,
        inner: e.inner,
        clear: if transparent { 0.72 } else { 0.0 },
    }
}
/// Pixels per mm at zoom 1.
fn base(size: [f32; 2], s: &Scene) -> f32 {
    size[0].min(size[1]) / s.diagonal
}
fn visible<'a>(s: &'a Scene, shown: &'a Shown, inner: bool) -> impl Iterator<Item = raster::Tri> {
    let inner = s.inner.iter().filter(move |_| inner);
    s.tris.iter().chain(&shown.simple).chain(inner).copied()
}
fn fit(s: &mut State, scene: &Scene, bodies: &Bodies, size: [f32; 2]) {
    let cam = Camera {
        yaw: s.yaw,
        pitch: s.pitch,
        scale: 1.0,
        pan: [0.0; 2],
    };
    let only = s.fit_selected && !s.fit;
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    let wanted = |id| {
        if only {
            s.selected.contains(id)
        } else {
            s.show_parts && !s.hidden.contains(id)
        }
    };
    let parts = bodies.items.iter().filter(|i| wanted(&i.id));
    let half = scene.size.map(|v| v / 2.0);
    let board = (!only).then(|| hand::corners(half.map(|v| -v), half));
    let all = parts.map(|i| hand::corners(i.lo, i.hi)).chain(board);
    for p in all.flatten() {
        let p = cam.turn(p);
        for k in 0..2 {
            (lo[k], hi[k]) = (lo[k].min(p[k]), hi[k].max(p[k]));
        }
    }
    // Around a part some of the board stays in view.
    let room = if only { 0.4 } else { 0.8 };
    let scale = (0..2)
        .map(|k| size[k] * room / (hi[k] - lo[k]))
        .fold(f32::MAX, f32::min);
    if scale.is_finite() && scale > 0.0 {
        s.zoom = (scale / base(size, scene)).min(ZOOM);
        s.pan = [0, 1].map(|k| (lo[k] + hi[k]) / 2.0);
    }
    (s.fit, s.fit_selected) = (false, false);
}
/// The largest zoom.
const ZOOM: f32 = 400.0;

/// The camera in points.
fn camera(s: &State, scene: &Scene, r: Rect) -> Camera {
    Camera {
        yaw: s.yaw,
        pitch: s.pitch,
        scale: base([r.width(), r.height()], scene) * s.zoom,
        pan: s.pan,
    }
}
/// A point on the screen to the view plane, mm.
fn plane(cam: &Camera, r: Rect, p: Pos2) -> [f32; 2] {
    let d = (p - r.center()) / cam.scale;
    [cam.pan[0] + d.x, cam.pan[1] - d.y]
}
/// A point of the scene to the screen.
fn screen(cam: &Camera, r: Rect, p: [f32; 3]) -> Pos2 {
    let [x, y, _] = cam.turn(p);
    r.center() + vec2(x - cam.pan[0], cam.pan[1] - y) * cam.scale
}
/// True while the camera moves.
fn navigate(
    ui: &egui::Ui,
    resp: &egui::Response,
    s: &mut State,
    scene: &Scene,
    bodies: &Bodies,
) -> bool {
    let r = resp.rect;
    let before = (s.yaw, s.pitch, s.zoom, s.pan);
    let d = resp.drag_delta();
    let shift = ui.input(|i| i.modifiers.shift);
    let left = resp.dragged_by(PointerButton::Primary);
    let cam = camera(s, scene, r);
    let find = |s: &State, p: Pos2| {
        let shown = |id| s.show_parts && !s.hidden.contains(&id);
        hand::pick(scene, bodies, shown, &cam, plane(&cam, r, p))
    };
    if resp.drag_started_by(PointerButton::Primary) {
        let from = ui.input(|i| i.pointer.press_origin());
        s.cache.pivot = from.and_then(|p| find(s, p)).map(|h| h.at);
    }
    let moves = [PointerButton::Middle, PointerButton::Secondary];
    if moves.into_iter().any(|b| resp.dragged_by(b)) || (left && shift) {
        s.pan = [s.pan[0] - d.x / cam.scale, s.pan[1] + d.y / cam.scale];
    } else if left {
        s.yaw = (s.yaw + d.x * 0.01).rem_euclid(2.0 * PI);
        s.pitch = (s.pitch - d.y * 0.01).clamp(0.0, PI);
        if let Some(p) = s.cache.pivot {
            let (from, to) = (cam.turn(p), camera(s, scene, r).turn(p));
            s.pan = [0, 1].map(|k| s.pan[k] + to[k] - from[k]);
        }
    }
    if let Some(p) = resp.hover_pos() {
        let (z, wheel) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta().y));
        let f = if z != 1.0 { z } else { (wheel * 0.004).exp() };
        // The point under the pointer stays in place.
        let cam = camera(s, scene, r);
        let from = plane(&cam, r, p);
        s.zoom = (s.zoom * f).clamp(0.05, ZOOM);
        let to = plane(&camera(s, scene, r), r, p);
        s.pan = [0, 1].map(|k| s.pan[k] + from[k] - to[k]);
    }
    if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.clicked()) {
        let hit = find(s, p);
        if s.measure {
            if let Some(h) = hit {
                if s.points.len() > 1 {
                    s.points.clear();
                }
                // A corner of the body near the pointer is meant exactly.
                let near = |c: &[f32; 3]| screen(&cam, r, *c).distance(p) < 10.0;
                s.points.push(h.corner.filter(near).unwrap_or(h.at));
            }
        } else {
            s.clicked = Some(hit.and_then(|h| h.part));
        }
        ui.ctx().request_repaint();
    }
    before != (s.yaw, s.pitch, s.zoom, s.pan)
}
/// The measured distance over the picture.
fn ruler(painter: &egui::Painter, r: Rect, cam: &Camera, points: &[[f32; 3]], t: &Tokens) {
    let ends: Vec<Pos2> = points.iter().map(|p| screen(cam, r, *p)).collect();
    for p in &ends {
        painter.circle(*p, 3.5, t.accent, Stroke::new(1.0, t.panel));
    }
    let ([a, b], [p, q]) = (points, &ends[..]) else {
        return;
    };
    painter.line_segment([*p, *q], Stroke::new(1.5, t.accent));
    let d = [0, 1, 2].map(|k| b[k] - a[k]);
    let text = format!(
        "{:.3} mm\nX {:.3}  Y {:.3}  Z {:.3}",
        hand::length(d),
        d[0].abs(),
        d[1].abs(),
        d[2].abs()
    );
    let font = FontId::proportional(Tokens::BODY);
    let label = painter.layout_no_wrap(text, font, t.text);
    let at = p.lerp(*q, 0.5) + vec2(12.0, 12.0);
    let back = Rect::from_min_size(at, label.size()).expand(6.0);
    painter.rect(
        back,
        4.0,
        t.panel,
        Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );
    painter.galley(at, label, t.text);
}

pub fn show(ui: &mut egui::Ui, p: &Arc<Project>, s: &mut State) {
    let (resp, painter) = ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
    let r = resp.rect;
    let tokens = Tokens::get(ui.ctx());
    painter.rect_filled(r, 0, tokens.canvas);
    let Some(b) = &p.board else {
        (s.notes, s.cache, s.size) = (Vec::new(), Cache::default(), [0.0; 3]);
        (s.report, s.points) = (Report::default(), Vec::new());
        return;
    };
    if r.width() < 1.0 || r.height() < 1.0 {
        return;
    }
    let card = open_card(s);
    let held = s
        .cache
        .scene
        .take()
        .filter(|(q, texels, _)| Arc::ptr_eq(p, q) && (*texels == 0) == card.is_some());
    let mut fresh = held.is_none();
    if fresh {
        // They may have been measured on something that moved.
        s.points.clear();
    }
    let (_, mut texels, mut scene) = held.unwrap_or_else(|| {
        let texels = if card.is_some() { 0 } else { TEXELS.0 };
        (
            p.clone(),
            texels,
            Arc::new(scene::build(b, &p.via_rules(), texels)),
        )
    });
    let paths = || {
        let all = b.footprints.values().flat_map(|f| &f.footprint.models);
        all.map(|m| m.path.as_str())
    };
    let mut absent = BTreeSet::new();
    if !s.show_absent {
        let out = cc_fab::not_fitted(p);
        let all = b.footprints.iter();
        absent.extend(
            all.filter(|(_, f)| !cc_fab::is_fitted(f, &out))
                .map(|(id, _)| *id),
        );
    }
    // The version is read first: a body that arrives meanwhile causes one more round, not a lost one.
    let locate = s.locate;
    let parts = |tolerance: f64| {
        let version = models::version();
        if let Some(locate) = locate {
            let ctx = ui.ctx().clone();
            models::request(paths(), locate, tolerance, move || ctx.request_repaint());
        }
        let known = locate.map(|_| tolerance);
        (
            version,
            tolerance,
            Arc::new(scene::bodies(b, &scene, known, &absent)),
        )
    };
    let held = s.cache.bodies.take();
    let tolerance = held.as_ref().map_or(models::COARSE, |h| h.1);
    let same = s.absent == absent;
    s.absent.clone_from(&absent);
    let held = held.filter(|h| !fresh && same && h.0 == models::version());
    let mut new = held.is_none();
    // Tall bodies that arrive later still fit, unless the user has moved the view since.
    s.fit |= new && !fresh && s.cache.fitted == Some((s.yaw, s.pitch, s.zoom, s.pan));
    let mut bodies = held.unwrap_or_else(|| parts(tolerance));
    let notes = [&scene.notes[..], &bodies.2.notes].concat();
    if s.notes != notes || s.size != scene.size {
        s.notes = notes;
        s.size = scene.size;
        // The bars around the picture were drawn before these were known.
        ui.ctx().request_repaint();
    }
    if scene.diagonal <= 0.0 {
        s.cache = Cache {
            scene: Some((p.clone(), texels, scene)),
            ..Cache::default()
        };
        return;
    }
    let size = [r.width(), r.height()];
    if s.fit || s.fit_selected {
        let all = s.fit;
        fit(s, &scene, &bodies.2, size);
        s.cache.fitted = all.then_some((s.yaw, s.pitch, s.zoom, s.pan));
    }
    let moving = navigate(ui, &resp, s, &scene, &bodies.2) | compass(ui, r, s, &scene);

    let max = ui.input(|i| i.max_texture_side).max(1);
    let ppp = ui
        .ctx()
        .pixels_per_point()
        .min(max as f32 / size[0].max(size[1]));
    let view = camera(s, &scene, r);
    let cam = Camera {
        scale: view.scale * ppp,
        ..view
    };
    let tolerance = if cam.scale < CLOSE {
        models::COARSE
    } else {
        models::FINE
    };
    if tolerance != bodies.1 {
        bodies = parts(tolerance);
        new = true;
    }
    if new {
        let known = !bodies.2.notes.contains(&LOADING);
        let report = known.then(|| hand::report(&scene, &bodies.2));
        let report = report.unwrap_or_default();
        if report != s.report {
            s.report = report;
            ui.ctx().request_repaint();
        }
        fresh = true;
    }
    // One texel per sample while the board fills the view; sharper when zoomed in.
    let want = (cam.scale * scene.diagonal * 2.0) as usize;
    let want = want.clamp(TEXELS.0, TEXELS.1).next_power_of_two();
    if want > texels && texels > 0 {
        (texels, scene) = (want, Arc::new(scene::build(b, &p.via_rules(), want)));
        fresh = true;
    }
    let hidden = s.show_parts.then(|| s.hidden.clone());
    let choice = (hidden, s.selected.clone(), tokens.accent);
    let shown = match s.cache.shown.take() {
        Some((c, shown)) if c == choice && !fresh => shown,
        _ => {
            fresh = true;
            let hidden = choice.0.as_ref();
            Arc::new(hidden.map_or_else(Shown::default, |h| bodies.2.shown(h, &choice.1, choice.2)))
        }
    };
    let key = Key {
        cam,
        colors: colors(&EdaTokens::get(ui.ctx()), s.mask, s.tin, s.transparent),
        size: size.map(|v| ((v * ppp).round() as usize).clamp(1, max)),
        ss: if moving && card.is_none() { 1 } else { 2 },
    };
    let mut frame = s
        .cache
        .frame
        .take()
        .filter(|f| f.1.is_none() == card.is_some());
    if fresh || frame.as_ref().is_none_or(|f| f.0 != key) {
        if let Some(card) = &card {
            let mut card = card.lock().unwrap_or_else(|e| e.into_inner());
            let id = card.draw(&scene, &shown, &key.cam, &key.colors, key.size);
            if id.is_none() {
                s.cache.refused = s.gpu.as_ref().map(|g| g.device.clone());
                ui.ctx().request_repaint();
            }
            frame = id.map(|id| (key, None, id));
        } else {
            let image = raster::render(
                visible(&scene, &shown, key.colors.clear > 0.0),
                &shown.real,
                &scene.masks,
                &key.cam,
                &key.colors,
                key.size,
                key.ss,
            );
            let options = egui::TextureOptions::LINEAR;
            let texture = match frame.and_then(|f| f.1) {
                Some(mut t) => {
                    t.set(image, options);
                    t
                }
                None => ui.ctx().load_texture("board3d", image, options),
            };
            let id = texture.id();
            frame = Some((key, Some(texture), id));
        }
    }
    if let Some((_, _, id)) = &frame {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        // On whole pixels, so that nothing is blurred.
        let snap = |v: f32| (v * ppp).round() / ppp;
        let at = Pos2::new(snap(r.min.x), snap(r.min.y));
        let size = vec2(key.size[0] as f32, key.size[1] as f32) / ppp;
        painter.image(*id, Rect::from_min_size(at, size), uv, Color32::WHITE);
    }
    gizmo(&painter, r, &view, &tokens);
    ruler(&painter, r, &view, &s.points, &tokens);
    let Cache {
        gpu,
        refused,
        fitted,
        pivot,
        ..
    } = std::mem::take(&mut s.cache);
    s.cache = Cache {
        scene: Some((p.clone(), texels, scene)),
        bodies: Some(bodies),
        shown: Some((choice, shown)),
        frame,
        gpu,
        refused,
        fitted,
        pivot,
    };
    if moving {
        ui.ctx().request_repaint(); // the sharp picture follows when the camera stops
    }
}
/// The renderer on the card of this window, if it has one that works.
fn open_card(s: &mut State) -> Option<Arc<Mutex<gpu::Gpu>>> {
    let state = s.gpu.as_ref();
    let state = state.filter(|g| s.cache.refused.as_ref() != Some(&g.device));
    let Some(state) = state else {
        s.cache.gpu = None;
        return None;
    };
    let held = s.cache.gpu.take();
    let works = |g: &Arc<Mutex<gpu::Gpu>>| {
        let g = g.lock().unwrap_or_else(|e| e.into_inner());
        g.works_on(state)
    };
    s.cache.gpu = match held {
        Some(g) if works(&g) => Some(g),
        // Lost: nothing more comes from this device.
        Some(_) => None,
        None => gpu::Gpu::new(state).map(|g| Arc::new(Mutex::new(g))),
    };
    if s.cache.gpu.is_none() {
        s.cache.refused = Some(state.device.clone());
    }
    s.cache.gpu.clone()
}

/// Length of the axes in the corner, and the room an end takes; small in a narrow preview.
fn axis(r: Rect) -> (f32, f32) {
    if r.width().min(r.height()) < 240.0 {
        (12.0, 5.0)
    } else {
        (26.0, 8.0)
    }
}
/// The ends of the axes: direction, letter, and the camera that looks from there.
const ENDS: [([f32; 3], &str, [f32; 2]); 6] = [
    ([1.0, 0.0, 0.0], "X", [1.5 * PI, FRAC_PI_2]),
    ([0.0, 1.0, 0.0], "Y", [PI, FRAC_PI_2]),
    ([0.0, 0.0, 1.0], "Z", [0.0, 0.0]),
    ([-1.0, 0.0, 0.0], "", [FRAC_PI_2, FRAC_PI_2]),
    ([0.0, -1.0, 0.0], "", [0.0, FRAC_PI_2]),
    ([0.0, 0.0, -1.0], "", [PI, PI]),
];
fn ends(r: Rect, cam: &Camera) -> [(f32, usize, Vec2); 6] {
    let mut all = [0, 1, 2, 3, 4, 5].map(|i| {
        let v = cam.turn(ENDS[i].0);
        (v[2], i, vec2(v[0], -v[1]) * axis(r).0)
    });
    // The nearest last.
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let c = middle(r).to_vec2();
    all.map(|(z, i, v)| (z, i, c + v))
}
fn middle(r: Rect) -> Pos2 {
    let (long, tip) = axis(r);
    let room = long + tip + long.min(12.0) / 2.0 + 6.0;
    r.right_top() + vec2(-room, room)
}
/// A click on the end of an axis looks from there. True if the view changed.
fn compass(ui: &egui::Ui, r: Rect, s: &mut State, scene: &Scene) -> bool {
    let (long, tip) = axis(r);
    let area = Rect::from_center_size(middle(r), Vec2::splat(2.0 * (long + tip)));
    let resp = ui.interact(area, ui.scope_id().with("compass"), egui::Sense::click());
    let resp = resp.on_hover_text("Click the end of an axis to look from there");
    let Some(p) = resp.interact_pointer_pos().filter(|_| resp.clicked()) else {
        return false;
    };
    let all = ends(r, &camera(s, scene, r));
    let hit = all
        .iter()
        .rev()
        .find(|e| e.2.to_pos2().distance(p) <= tip + 1.0);
    if let Some((_, i, _)) = hit {
        let [yaw, pitch] = ENDS[*i].2;
        s.look(yaw, pitch);
        ui.ctx().request_repaint();
    }
    hit.is_some()
}
/// The axes of the board in the corner of the view.
fn gizmo(painter: &egui::Painter, r: Rect, cam: &Camera, t: &Tokens) {
    let (c, (_, tip)) = (middle(r), axis(r));
    for (_, i, at) in ends(r, cam) {
        let (at, name) = (at.to_pos2(), ENDS[i].1);
        let color = [t.error, t.success, t.accent][i % 3];
        if name.is_empty() {
            painter.circle(at, tip * 0.6, t.canvas, Stroke::new(1.0, color));
            continue;
        }
        painter.line_segment([c, at], Stroke::new(1.5, color));
        painter.circle_filled(at, tip, color);
        // A letter does not fit into a small end; the colors stay.
        if tip < 8.0 {
            continue;
        }
        let font = FontId::proportional(Tokens::BODY - 1.0);
        painter.text(at, Align2::CENTER_CENTER, name, font, t.canvas);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_model::*;

    fn frame(
        ctx: &egui::Context,
        p: &Arc<Project>,
        s: &mut State,
        events: Vec<egui::Event>,
    ) -> usize {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 200.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| show(ui, p, s));
        let id = s.cache.frame.as_ref().map(|f| f.2);
        let n = out
            .textures_delta
            .set
            .iter()
            .filter(|d| Some(d.0) == id.as_ref())
            .count();
        out.textures_delta.clear();
        n
    }
    #[test]
    fn renders_only_on_change_and_drag_orbits() {
        let ctx = egui::Context::default();
        let mut p = Arc::new(samples::divider());
        let mut s = State::default();
        let run = |p: &Arc<Project>, s: &mut State, e| frame(&ctx, p, s, e);
        run(&p, &mut s, vec![]);
        assert_eq!(run(&p, &mut s, vec![]), 0);
        s.show_parts = false;
        assert_eq!(run(&p, &mut s, vec![]), 1);
        assert_eq!(run(&p, &mut s, vec![]), 0);
        Arc::make_mut(&mut p).name = "edited".into();
        assert_eq!(run(&p, &mut s, vec![]), 1);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let (a, b) = (Pos2::new(150.0, 100.0), Pos2::new(190.0, 80.0));
        let yaw = s.yaw;
        run(&p, &mut s, vec![egui::Event::PointerMoved(a)]);
        run(&p, &mut s, vec![button(a, true)]);
        run(&p, &mut s, vec![egui::Event::PointerMoved(b)]);
        run(&p, &mut s, vec![button(b, false)]);
        assert!(
            (s.yaw - yaw - 0.4).abs() < 1e-3 && (s.pitch - 1.1).abs() < 1e-3,
            "{} {}",
            s.yaw,
            s.pitch
        );
        Arc::make_mut(&mut p).board = None;
        run(&p, &mut s, vec![]);
        assert!(s.cache.frame.is_none());
    }
    #[test]
    fn front_and_back_show_the_right_side() {
        let mut p = samples::divider();
        let b = p.board.as_mut().unwrap();
        // One track on each side, on the left half of the board.
        for (id, layer, y) in [(1, F_CU, 25.0), (2, B_CU, 5.0)] {
            let seg = Seg::Line {
                a: Pt::mm(2.0, y),
                b: Pt::mm(18.0, y),
            };
            let t = Track {
                net: None,
                layer,
                width: Nm::mm(2.0),
                seg,
                locked: false,
            };
            b.tracks.insert(TrackId(id), t);
        }
        let scene = scene::build(b, &ViaRules::default(), 1024);
        let c = colors(&EdaTokens::dark(), MaskColor::Green, false, false);
        let look = |yaw, pitch| {
            let cam = Camera {
                yaw,
                pitch,
                scale: 10.0,
                pan: [0.0; 2],
            };
            raster::render(
                visible(&scene, &Shown::default(), false),
                &[],
                &scene.masks,
                &cam,
                &c,
                [500, 400],
                1,
            )
        };
        // Board x, y in mm to a pixel; the back is mirrored in x.
        let at = |i: &egui::ColorImage, x: f32, y: f32| {
            i.pixels()[(50.0 + y * 10.0) as usize * 500 + (50.0 + x * 10.0) as usize]
        };
        let (front, back) = (look(0.0, 0.0), look(PI, PI));
        let green = |c: Color32| c.g();
        let copper = green(at(&front, 10.0, 25.0));
        assert!(copper > green(at(&front, 10.0, 5.0)) + 20);
        assert_eq!(copper, green(at(&back, 30.0, 5.0)));
        assert!(
            copper > green(at(&back, 10.0, 5.0)) + 20 && copper > green(at(&back, 30.0, 25.0)) + 20
        );
        // Outside the board, and through the 1 mm hole of V1.
        assert_eq!(at(&front, -2.0, 5.0), Color32::TRANSPARENT);
        assert_eq!(at(&front, 5.73, 15.0), Color32::TRANSPARENT);
    }
}
