//! 3D picture of the board, drawn on the CPU into a texture.
mod raster;
mod scene;
use cc_look::{EdaTokens, Tokens};
use cc_model::Project;
use egui::{Align2, Color32, FontId, PointerButton, Pos2, Rect, Stroke, vec2};
use raster::{COPPER, Camera, Colors, OPEN, SILK};
use scene::Scene;
use std::f32::consts::PI;
use std::sync::Arc;

const TEXELS: (usize, usize) = (1024, 4096);

#[derive(Clone, Debug)]
pub struct State {
    /// Radians. Yaw 0 and pitch 0 look at the front from straight above.
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub show_parts: bool,
    /// The point of the view plane (mm, y up) in the middle of the picture.
    pub pan: [f32; 2],
    /// Fit the picture into the view on the next frame.
    pub fit: bool,
    /// What the picture does not show, for the status pills.
    pub notes: Vec<&'static str>,
    cache: Cache,
}
impl Default for State {
    fn default() -> Self {
        State {
            yaw: 0.5,
            pitch: 0.9,
            zoom: 1.0,
            show_parts: true,
            pan: [0.0; 2],
            fit: true,
            notes: Vec::new(),
            cache: Cache::default(),
        }
    }
}
impl State {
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
    parts: bool,
}
#[derive(Clone, Default)]
struct Cache {
    /// Holding the project keeps its address unique, so comparing pointers is safe.
    scene: Option<(Arc<Project>, usize, Arc<Scene>)>,
    frame: Option<(Key, egui::TextureHandle)>,
}
impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cache")
    }
}

fn colors(e: &EdaTokens) -> Colors {
    let laminate = e.pad.lerp_to_gamma(e.board, 0.4);
    let bare = e.mask.lerp_to_gamma(Color32::BLACK, 0.45);
    // The light theme's silkscreen token is dark, made for a white canvas.
    let silk = e.silk.lerp_to_gamma(Color32::WHITE, 0.6);
    Colors {
        face: std::array::from_fn(|i| {
            let on = |flag: u8| i & usize::from(flag) != 0;
            match () {
                () if on(SILK) => silk,
                () if on(OPEN) && on(COPPER) => e.pad,
                () if on(OPEN) => laminate,
                () if on(COPPER) => e.mask,
                () => bare,
            }
        }),
        laminate,
        metal: e.pad,
        body: e.pin.lerp_to_gamma(Color32::BLACK, 0.55),
    }
}
/// Pixels per mm at zoom 1.
fn base(size: [f32; 2], s: &Scene) -> f32 {
    size[0].min(size[1]) / s.diagonal
}
fn visible(s: &Scene, parts: bool) -> &[raster::Tri] {
    &s.tris[..if parts { s.tris.len() } else { s.parts_from }]
}
fn fit(s: &mut State, scene: &Scene, size: [f32; 2]) {
    let cam = Camera {
        yaw: s.yaw,
        pitch: s.pitch,
        scale: 1.0,
        pan: [0.0; 2],
    };
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in visible(scene, s.show_parts).iter().flat_map(|t| t.at) {
        let p = cam.turn(p);
        for k in 0..2 {
            (lo[k], hi[k]) = (lo[k].min(p[k]), hi[k].max(p[k]));
        }
    }
    let scale = (0..2)
        .map(|k| size[k] * 0.8 / (hi[k] - lo[k]))
        .fold(f32::MAX, f32::min);
    if scale.is_finite() && scale > 0.0 {
        s.zoom = scale / base(size, scene);
        s.pan = [0, 1].map(|k| (lo[k] + hi[k]) / 2.0);
    }
    s.fit = false;
}
/// True while the camera moves.
fn navigate(ui: &egui::Ui, resp: &egui::Response, s: &mut State, scene: &Scene) -> bool {
    let size = [resp.rect.width(), resp.rect.height()];
    let before = (s.yaw, s.pitch, s.zoom, s.pan);
    let d = resp.drag_delta();
    let shift = ui.input(|i| i.modifiers.shift);
    let left = resp.dragged_by(PointerButton::Primary);
    if resp.dragged_by(PointerButton::Middle) || (left && shift) {
        let scale = base(size, scene) * s.zoom;
        s.pan = [s.pan[0] - d.x / scale, s.pan[1] + d.y / scale];
    } else if left {
        s.yaw = (s.yaw + d.x * 0.01).rem_euclid(2.0 * PI);
        s.pitch = (s.pitch - d.y * 0.01).clamp(0.0, PI);
    }
    if let Some(p) = resp.hover_pos() {
        let (z, wheel) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta().y));
        let f = if z != 1.0 { z } else { (wheel * 0.004).exp() };
        let zoom = (s.zoom * f).clamp(0.05, 100.0);
        // The point under the pointer stays in place.
        let off = p - resp.rect.center();
        let k = (1.0 / s.zoom - 1.0 / zoom) / base(size, scene);
        s.pan = [s.pan[0] + off.x * k, s.pan[1] - off.y * k];
        s.zoom = zoom;
    }
    before != (s.yaw, s.pitch, s.zoom, s.pan)
}

pub fn show(ui: &mut egui::Ui, p: &Arc<Project>, s: &mut State) {
    let (resp, painter) = ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
    let r = resp.rect;
    painter.rect_filled(r, 0, Tokens::get(ui.ctx()).canvas);
    let Some(b) = &p.board else {
        (s.notes, s.cache) = (Vec::new(), Cache::default());
        return;
    };
    if r.width() < 1.0 || r.height() < 1.0 {
        return;
    }
    let held = s.cache.scene.take().filter(|(q, _, _)| Arc::ptr_eq(p, q));
    let mut fresh = held.is_none();
    let (_, mut texels, mut scene) =
        held.unwrap_or_else(|| (p.clone(), TEXELS.0, Arc::new(scene::build(b, TEXELS.0))));
    s.notes.clone_from(&scene.notes);
    if scene.diagonal <= 0.0 {
        s.cache = Cache {
            scene: Some((p.clone(), texels, scene)),
            frame: None,
        };
        return;
    }
    let size = [r.width(), r.height()];
    if s.fit {
        fit(s, &scene, size);
    }
    let moving = navigate(ui, &resp, s, &scene);

    let max = ui.input(|i| i.max_texture_side).max(1);
    let ppp = ui
        .ctx()
        .pixels_per_point()
        .min(max as f32 / size[0].max(size[1]));
    let cam = Camera {
        yaw: s.yaw,
        pitch: s.pitch,
        scale: base(size, &scene) * s.zoom * ppp,
        pan: s.pan,
    };
    // One texel per sample while the board fills the view; sharper when zoomed in.
    let want = (cam.scale * scene.diagonal * 2.0) as usize;
    let want = want.clamp(TEXELS.0, TEXELS.1).next_power_of_two();
    if want > texels {
        (texels, scene) = (want, Arc::new(scene::build(b, want)));
        fresh = true;
    }
    let key = Key {
        cam,
        colors: colors(&EdaTokens::get(ui.ctx())),
        size: size.map(|v| ((v * ppp).round() as usize).clamp(1, max)),
        ss: if moving { 1 } else { 2 },
        parts: s.show_parts,
    };
    let texture = match s.cache.frame.take() {
        Some((k, t)) if k == key && !fresh => t,
        old => {
            let image = raster::render(
                visible(&scene, key.parts),
                &scene.masks,
                &key.cam,
                &key.colors,
                key.size,
                key.ss,
            );
            let options = egui::TextureOptions::LINEAR;
            match old {
                Some((_, mut t)) => {
                    t.set(image, options);
                    t
                }
                None => ui.ctx().load_texture("board3d", image, options),
            }
        }
    };
    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    painter.image(texture.id(), r, uv, Color32::WHITE);
    compass(&painter, r, &key.cam, &Tokens::get(ui.ctx()));
    s.cache = Cache {
        scene: Some((p.clone(), texels, scene)),
        frame: Some((key, texture)),
    };
    if moving {
        ui.ctx().request_repaint(); // the sharp picture follows when the camera stops
    }
}

fn compass(painter: &egui::Painter, r: Rect, cam: &Camera, t: &Tokens) {
    const SIZE: f32 = 28.0;
    let c = r.right_top() + vec2(-SIZE - 24.0, SIZE + 24.0);
    painter.circle(c, SIZE + 12.0, t.panel, Stroke::new(1.0, t.border));
    let mut axes = [
        ([1.0, 0.0, 0.0], "X", t.error),
        ([0.0, 1.0, 0.0], "Y", t.success),
        ([0.0, 0.0, 1.0], "Z", t.accent),
    ]
    .map(|(v, name, color)| (cam.turn(v), name, color));
    axes.sort_by(|a, b| a.0[2].total_cmp(&b.0[2]));
    for (v, name, color) in axes {
        let end = c + vec2(v[0], -v[1]) * SIZE;
        painter.line_segment([c, end], Stroke::new(2.0, color));
        painter.circle_filled(end, 7.0, color);
        painter.text(
            end,
            Align2::CENTER_CENTER,
            name,
            FontId::proportional(Tokens::BODY - 2.0),
            t.on_accent,
        );
    }
    let side = if cam.pitch.cos() >= 0.0 {
        "Front"
    } else {
        "Back"
    };
    painter.text(
        c + vec2(0.0, SIZE + 24.0),
        Align2::CENTER_CENTER,
        side,
        FontId::proportional(Tokens::BODY),
        t.text_dim,
    );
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
        let id = s.cache.frame.as_ref().map(|f| f.1.id());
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
            "{s:?}"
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
        let scene = scene::build(b, 1024);
        let c = colors(&EdaTokens::dark());
        let look = |yaw, pitch| {
            let cam = Camera {
                yaw,
                pitch,
                scale: 10.0,
                pan: [0.0; 2],
            };
            raster::render(
                visible(&scene, false),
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
