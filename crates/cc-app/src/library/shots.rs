//! Draws the views without a window. `CC_SHOTS=<folder> cargo test -p cc-app shots -- --ignored` writes pictures.
use super::*;
use egui::{Color32, Pos2, Rect, vec2};
use std::collections::HashMap;

/// Fills the triangles of a frame, with their textures.
fn paint(
    ctx: &egui::Context,
    out: egui::FullOutput,
    size: egui::Vec2,
    textures: &mut HashMap<egui::TextureId, egui::ColorImage>,
) -> egui::ColorImage {
    let (w, h) = (size.x as usize, size.y as usize);
    let mut image = egui::ColorImage::filled([w, h], Color32::BLACK);
    let prims = ctx.tessellate(out.shapes, 1.0);
    for p in prims {
        let egui::epaint::Primitive::Mesh(m) = p.primitive else {
            continue;
        };
        let clip = p.clip_rect.intersect(Rect::from_min_size(Pos2::ZERO, size));
        let Some(tex) = textures.get(&m.texture_id) else {
            continue;
        };
        for t in m.indices.chunks_exact(3) {
            let v = [0, 1, 2].map(|i| m.vertices[t[i] as usize]);
            let around = Rect::from_points(&v.map(|v| v.pos)).intersect(clip);
            if !around.is_positive() {
                continue;
            }
            let edge = |a: Pos2, b: Pos2, p: Pos2| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
            let area = edge(v[0].pos, v[1].pos, v[2].pos);
            if area == 0.0 {
                continue;
            }
            for y in around.top().floor() as usize..(around.bottom().ceil() as usize).min(h) {
                for x in around.left().floor() as usize..(around.right().ceil() as usize).min(w) {
                    let q = Pos2::new(x as f32 + 0.5, y as f32 + 0.5);
                    if !clip.contains(q) {
                        continue;
                    }
                    let k = [
                        edge(v[1].pos, v[2].pos, q) / area,
                        edge(v[2].pos, v[0].pos, q) / area,
                        edge(v[0].pos, v[1].pos, q) / area,
                    ];
                    if k.iter().any(|k| *k < 0.0) {
                        continue;
                    }
                    let uv = |f: fn(&egui::epaint::Vertex) -> f32| (0..3).map(|i| k[i] * f(&v[i])).sum::<f32>();
                    let [tw, th] = tex.size();
                    let (u, s) = (uv(|v| v.uv.x) * tw as f32 - 0.5, uv(|v| v.uv.y) * th as f32 - 0.5);
                    let texel = |x: f32, y: f32| {
                        let at = |v: f32, n: usize| (v.max(0.0) as usize).min(n - 1);
                        tex.pixels()[at(y, th) * tw + at(x, tw)].to_array().map(f32::from)
                    };
                    let (fu, fs) = (u - u.floor(), s - s.floor());
                    let c = [
                        (texel(u.floor(), s.floor()), (1.0 - fu) * (1.0 - fs)),
                        (texel(u.floor() + 1.0, s.floor()), fu * (1.0 - fs)),
                        (texel(u.floor(), s.floor() + 1.0), (1.0 - fu) * fs),
                        (texel(u.floor() + 1.0, s.floor() + 1.0), fu * fs),
                    ];
                    let color: [f32; 4] = std::array::from_fn(|i| {
                        let t: f32 = c.iter().map(|(p, k)| p[i] * k).sum();
                        let v: f32 = (0..3).map(|j| k[j] * f32::from(v[j].color.to_array()[i])).sum();
                        t * v / 255.0
                    });
                    let old = image.pixels()[y * w + x].to_array().map(f32::from);
                    let mix = |i: usize| (color[i] + old[i] * (1.0 - color[3] / 255.0)).min(255.0) as u8;
                    image.pixels_mut()[y * w + x] = Color32::from_rgb(mix(0), mix(1), mix(2));
                }
            }
        }
    }
    image
}
/// Runs frames until the background work is done, and draws the last one.
fn shot(name: &str, size: egui::Vec2, light: bool, s: &mut AppState, mut body: impl FnMut(&mut egui::Ui, &mut AppState)) {
    let ctx = egui::Context::default();
    let look = if light {
        cc_look::Tokens::light()
    } else {
        cc_look::Tokens::dark()
    };
    cc_look::fonts::install(&ctx);
    look.apply(&ctx);
    let mut textures = HashMap::<egui::TextureId, egui::ColorImage>::new();
    let mut last = None;
    for i in 0..14 {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            focused: true,
            time: Some(f64::from(i)),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| body(ui, s));
        for (id, deltas) in &out.textures_delta.set {
            for delta in deltas {
                let egui::ImageData::Color(new) = &delta.image;
                let Some([x, y]) = delta.pos else {
                    textures.insert(*id, egui::ColorImage::clone(new));
                    continue;
                };
                let old = textures.get_mut(id).unwrap();
                let ([w, h], width) = (new.size(), old.size()[0]);
                for row in 0..h {
                    let to = (y + row) * width + x;
                    old.pixels_mut()[to..to + w].copy_from_slice(&new.pixels()[row * w..(row + 1) * w]);
                }
            }
        }
        out.textures_delta.clear();
        last = Some(out);
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    let image = paint(&ctx, last.unwrap(), size, &mut textures);
    use eframe::icon_data::IconDataExt as _;
    let icon = egui::IconData {
        rgba: image.as_raw().to_vec(),
        width: size.x as u32,
        height: size.y as u32,
    };
    let png = icon.to_png_bytes();
    let theme = if light { "light" } else { "dark" };
    let dir = std::path::PathBuf::from(std::env::var_os("CC_SHOTS").expect("CC_SHOTS is not set"));
    std::fs::write(dir.join(format!("{name}-{}-{theme}.png", size.x)), png.unwrap()).unwrap();
}
fn schematic_dock(ui: &mut egui::Ui, s: &mut AppState) {
    cc_ui::dock::left(ui, "shot_parts", |ui| {
        parts_panel::show(ui, s);
    });
    let tk = cc_look::Tokens::get(ui.ctx());
    let rest = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rest, 0.0, tk.canvas);
}
#[test]
#[ignore = "writes pictures and needs CC_SHOTS"]
fn shots() {
    let started = std::time::Instant::now();
    cc_library::open_default(&Cancel::default()).unwrap();
    let n = cc_library::shared().map_or(0, |x| x.entries.len());
    println!("{n} installed parts in {:?}", started.elapsed());
    let state = || AppState::new(cc_engine::Session::new(samples::divider()));
    for size in [vec2(1280.0, 640.0), vec2(1920.0, 1000.0)] {
        for light in [false, true] {
            let mut s = state();
            shot("empty", size, light, &mut s, schematic_dock);
            s.parts.search_for("LM358");
            shot("search", size, light, &mut s, schematic_dock);
            s.parts.search_for("NE5532");
            shot("search2", size, light, &mut s, schematic_dock);
            s.parts.search_for("zzz");
            shot("nothing", size, light, &mut s, schematic_dock);
            let mut s = state();
            s.library.installed = true;
            s.library.browser.search_for(if n > 0 { "LM358" } else { "opamp" });
            shot("installed", size, light, &mut s, show);
            apply(&mut s, "part.add");
            let mut part = s.library.part();
            part.footprint = wizard::Wizard::new(wizard::Family::Soic).build().ok();
            let p = s.session.project().clone();
            s.library.edit(&p, part);
            s.library.footprint.fitted = false;
            s.library.sel = Some(Sel::Pad(1));
            shot("opamp", size, light, &mut s, show);
            s.library.sel = None;
            s.library.findings = true;
            s.library.pane = Pane::Pins;
            shot("pins", size, light, &mut s, show);
            s.library.pane = Pane::Both;
            apply(&mut s, "part.wizard");
            s.library.panel = Panel::Wizard(wizard::Wizard::new(wizard::Family::Qfn));
            shot("wizard", size, light, &mut s, show);
            let mut s = AppState::new(cc_engine::Session::new(Project::default()));
            shot("blank", size, light, &mut s, show);
        }
    }
}
