//! Pictures of the workspace for people to look at.
//! `PCB_PICTURES=/some/folder cargo test -p cc-app --release pcb::tests::pictures -- --ignored`
use super::*;
use eframe::icon_data::IconDataExt as _;
use egui::{Pos2, TextureId, epaint};
use std::collections::HashMap;

pub struct Image {
    size: [usize; 2],
    px: Vec<[f32; 4]>,
}
pub type Textures = HashMap<TextureId, Image>;
pub fn load(set: &mut Textures, delta: &epaint::textures::TexturesDelta) {
    for (id, d) in delta
        .set
        .iter()
        .flat_map(|(id, v)| v.iter().map(move |d| (id, d)))
    {
        let epaint::ImageData::Color(c) = &d.image;
        let size = c.resolution();
        let px = |c: &egui::Color32| c.to_array().map(|v| f32::from(v) / 255.0);
        let new: Vec<_> = c.pixels().iter().map(px).collect();
        let Some([x0, y0]) = d.pos else {
            set.insert(*id, Image { size, px: new });
            continue;
        };
        let to = set.get_mut(id).unwrap();
        for y in 0..size[1] {
            let at = (y0 + y) * to.size[0] + x0;
            to.px[at..at + size[0]].copy_from_slice(&new[y * size[0]..][..size[0]]);
        }
    }
}
/// Paints the triangles of a frame; premultiplied colors, nearest texel between the four around it.
pub fn paint(
    prims: &[egui::ClippedPrimitive],
    tex: &Textures,
    w: usize,
    h: usize,
    k: f32,
) -> Vec<u8> {
    let mut out = vec![[0.0_f32; 3]; w * h];
    for prim in prims {
        let epaint::Primitive::Mesh(m) = &prim.primitive else {
            continue;
        };
        let Some(t) = tex.get(&m.texture_id) else {
            continue;
        };
        let clip = prim.clip_rect;
        let lim = |v: f32, n: usize| (v * k).round().clamp(0.0, n as f32) as usize;
        let (cx0, cx1) = (lim(clip.min.x, w), lim(clip.max.x, w));
        let (cy0, cy1) = (lim(clip.min.y, h), lim(clip.max.y, h));
        for tri in m.indices.as_chunks::<3>().0 {
            let v = tri.map(|i| m.vertices[i as usize]);
            let p = v.map(|v| (v.pos.x * k, v.pos.y * k));
            let area =
                (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
            if area == 0.0 {
                continue;
            }
            let span = |f: fn(&(f32, f32)) -> f32, lo: usize, hi: usize| {
                let v = p.each_ref().map(f);
                let a = v
                    .iter()
                    .copied()
                    .fold(f32::MAX, f32::min)
                    .floor()
                    .max(lo as f32);
                let z = v
                    .iter()
                    .copied()
                    .fold(f32::MIN, f32::max)
                    .ceil()
                    .min(hi as f32);
                a as usize..(z.max(a)) as usize
            };
            for y in span(|p| p.1, cy0, cy1) {
                for x in span(|p| p.0, cx0, cx1) {
                    let q = (x as f32 + 0.5, y as f32 + 0.5);
                    let side = |a: (f32, f32), b: (f32, f32)| {
                        ((b.0 - a.0) * (q.1 - a.1) - (q.0 - a.0) * (b.1 - a.1)) / area
                    };
                    let b = [side(p[1], p[2]), side(p[2], p[0]), side(p[0], p[1])];
                    // The top left rule is not needed here: shared edges may be painted twice.
                    if b.iter().any(|v| *v < 0.0) {
                        continue;
                    }
                    let mix = |f: fn(&epaint::Vertex) -> f32| {
                        (0..3).map(|i| b[i] * f(&v[i])).sum::<f32>()
                    };
                    let (u, r) = (mix(|v| v.uv.x), mix(|v| v.uv.y));
                    let (tx, ty) = (u * t.size[0] as f32 - 0.5, r * t.size[1] as f32 - 0.5);
                    let at = |x: f32, y: f32| {
                        let x = x.clamp(0.0, t.size[0] as f32 - 1.0) as usize;
                        let y = y.clamp(0.0, t.size[1] as f32 - 1.0) as usize;
                        t.px[y * t.size[0] + x]
                    };
                    let (fx, fy) = (tx - tx.floor(), ty - ty.floor());
                    let c = [
                        mix(|v| f32::from(v.color.r())),
                        mix(|v| f32::from(v.color.g())),
                        mix(|v| f32::from(v.color.b())),
                        mix(|v| f32::from(v.color.a())),
                    ];
                    let (a, bb, cc, d) = (
                        at(tx.floor(), ty.floor()),
                        at(tx.floor() + 1.0, ty.floor()),
                        at(tx.floor(), ty.floor() + 1.0),
                        at(tx.floor() + 1.0, ty.floor() + 1.0),
                    );
                    let s: [f32; 4] = std::array::from_fn(|i| {
                        let top = a[i] * (1.0 - fx) + bb[i] * fx;
                        let low = cc[i] * (1.0 - fx) + d[i] * fx;
                        (top * (1.0 - fy) + low * fy) * c[i]
                    });
                    let o = &mut out[y * w + x];
                    for i in 0..3 {
                        o[i] = s[i] + o[i] * (1.0 - s[3] / 255.0);
                    }
                }
            }
        }
    }
    let byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    out.iter()
        .flat_map(|c| [byte(c[0]), byte(c[1]), byte(c[2]), 255])
        .collect()
}
/// Toolbar and workspace, as the application shows them.
fn shoot(
    name: &str,
    size: (usize, usize),
    light: bool,
    s: &mut AppState,
    at: Option<Pt>,
    tab: usize,
) {
    let Some(dir) = std::env::var_os("PCB_PICTURES") else {
        println!("PCB_PICTURES is not set; no pictures were written");
        return;
    };
    let ctx = egui::Context::default();
    cc_look::fonts::install(&ctx);
    let t = if light {
        Tokens::light()
    } else {
        Tokens::dark()
    };
    t.apply(&ctx);
    let (w, h) = size;
    let mut tex = Textures::new();
    let mut last = None;
    let mut done = 0;
    for i in 0..2000 {
        let spot = at
            .zip(local(|l| l.canvas))
            .map(|(q, r)| s.board.view.to_screen(r, q));
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(w as f32, h as f32),
            )),
            time: Some(f64::from(i) * 0.05),
            events: spot.map(egui::Event::PointerMoved).into_iter().collect(),
            focused: true,
            ..Default::default()
        };
        let out = ctx.run_ui(input, |ui| {
            egui::Panel::top("bars")
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    let key = |id: &str| s.prefs.key_text(id);
                    let mut tab = tab;
                    shell::toolbar(ui, &tabs(s), &mut tab, Some("route.auto"), &key);
                });
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(t.canvas))
                .show(ui, |ui| show(ui, s));
        });
        load(&mut tex, &out.textures_delta);
        let mut out = out;
        out.textures_delta.clear();
        last = Some(ctx.tessellate(out.shapes, out.pixels_per_point));
        if local(|l| l.check.is_current(s.session.project())) {
            done += 1;
            if done > 12 {
                break;
            }
        } else {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    let theme = if light { "light" } else { "dark" };
    let file = format!("{name}-{theme}-{w}.png");
    let image = egui::IconData {
        rgba: paint(&last.unwrap(), &tex, w, h, 1.0),
        width: w as u32,
        height: h as u32,
    };
    let png = image.to_png_bytes().unwrap();
    std::fs::write(std::path::Path::new(&dir).join(file), png).unwrap();
}
const SIZES: [(usize, usize); 2] = [(1280, 720), (1920, 1080)];

/// The sample routed and poured, with a second copper layer, a keepout and text.
pub fn routed() -> AppState {
    let mut s = AppState::new(Session::new(samples::divider()));
    let ring = |a: f64, b: f64, c: f64, d: f64| {
        json!([Pt::mm(a, b), Pt::mm(c, b), Pt::mm(c, d), Pt::mm(a, d)])
    };
    let text = |at, text: &str, layer| {
        let kind = DrawingKind::Text {
            at,
            text: text.into(),
            height: Nm::mm(1.5),
            rot: Angle(0),
        };
        json!({"layer": layer, "width": 180_000, "kind": kind})
    };
    for (id, p) in [
        ("route.auto", json!({})),
        (
            "zone.set",
            json!({"net": "0", "layers": [0, 31], "outline": ring(0.5, 0.5, 39.5, 29.5)}),
        ),
        (
            "zone.set",
            json!({"layers": [31], "outline": ring(27.0, 2.0, 38.0, 7.0), "keepout": true}),
        ),
        (
            "board.hole",
            json!({"at": Pt::mm(3.5, 26.5), "drill": 3_200_000}),
        ),
        (
            "board.shape",
            text(Pt::mm(20.0, 27.0), "DIVIDER REV A", F_SILK),
        ),
        ("board.shape", text(Pt::mm(20.0, 24.0), "BOTTOM", B_SILK)),
        ("pour.fill", json!({})),
    ] {
        s.run(id, p);
        if let Some(n) = s.notice.take() {
            println!("{id}: {n}");
        }
    }
    s
}
/// 300 parts of 16 pads with tracks between them.
pub fn dense() -> AppState {
    let mut p = samples::divider();
    let b = p.board.as_mut().unwrap();
    let mut part = b.footprints.values().next().unwrap().clone();
    b.footprints.clear();
    part.symbol = None;
    let pad = |i: u32| {
        let side = f64::from(i / 8) * 2.0 - 1.0;
        Pad {
            margin: Default::default(),
            number: (i + 1).to_string(),
            at: Pt::mm(side * 2.7, (f64::from(i % 8) - 3.5) * 1.27 * -side),
            rot: Angle(0),
            size: Pt::mm(1.6, 0.6),
            shape: PadShape::RoundRect {
                radius: Nm(150_000),
            },
            drill: None,
            layers: vec![F_CU],
        }
    };
    part.footprint.pads = (0..16).map(pad).collect();
    for i in 0..300_u32 {
        part.at = Pt::mm(
            5.0 + f64::from(i % 20) * 9.0,
            8.0 + f64::from(i / 20) * 13.0,
        );
        part.back = i % 7 == 3;
        part.designator = format!("U{}", i + 1);
        part.nets = (0..16)
            .map(|k| {
                (
                    (k + 1).to_string(),
                    NetName(format!("D{}", (i * 5 + k) % 900)),
                )
            })
            .collect();
        b.footprints
            .insert(FootprintId(1000 + u128::from(i)), part.clone());
        for k in 0..12_u32 {
            let y = 2.0 + f64::from(i / 20) * 13.0 + f64::from(k) * 0.9;
            let a = Pt::mm(8.8 + f64::from(i % 20) * 9.0, y);
            let track = Track {
                net: Some(NetName(format!("D{}", (i + k) % 900))),
                layer: if k % 3 == 0 { F_CU } else { B_CU },
                width: Nm::mm(0.2),
                seg: Seg::Line {
                    a,
                    b: a + Pt::mm(1.3, if k % 2 == 0 { 0.0 } else { 0.6 }),
                },
                locked: false,
            };
            b.tracks.insert(TrackId(u128::from(i * 12 + k)), track);
        }
    }
    let mut s = AppState::new(Session::new(p));
    s.run(
        "board.outline",
        json!({"width": 185_000_000, "height": 205_000_000}),
    );
    s
}

#[test]
#[ignore = "writes pictures"]
fn pictures() {
    for light in [false, true] {
        for size in SIZES {
            let mut s = routed();
            local(|l| *l = Local::default());
            shoot("sample", size, light, &mut s, None, 0);
            s.board.selected = vec![Item::Footprint(part(&s, "R1"))];
            local(|l| l.left.tab = left::Shown::Nets);
            shoot("part", size, light, &mut s, None, 0);
            let mut s = dense();
            local(|l| l.left.tab = left::Shown::Checks);
            shoot("dense", size, light, &mut s, None, 2);
            let mut p = samples::divider();
            p.board = None;
            local(|l| *l = Local::default());
            shoot(
                "empty",
                size,
                light,
                &mut AppState::new(Session::new(p)),
                None,
                0,
            );
        }
    }
}
#[test]
#[ignore = "writes pictures"]
fn tool_pictures() {
    let size = SIZES[0];
    for light in [false, true] {
        local(|l| *l = Local::default());
        let mut s = AppState::new(Session::new(samples::divider()));
        tools::start(&mut s, "track");
        let f = &board_of(&s).footprints[&part(&s, "R1")];
        let start = cc_geom::place(f.footprint.pads[1].at, f.at, f.rot, f.back);
        s.board.draft = vec![start];
        shoot("track", size, light, &mut s, Some(Pt::mm(30.0, 12.0)), 1);
        local(|l| l.tools = tools::Options::default());
        let ctx = egui::Context::default();
        ctx.run_ui(Default::default(), |ui| tools::open_popup(ui.ctx()))
            .textures_delta
            .clear();
        s.board.single = true;
        shoot("popup", size, light, &mut s, Some(Pt::mm(30.0, 12.0)), 1);
        s.board.single = false;
        tools::start(&mut s, "select");
        s.board.selected = ["D1", "R2"].map(|n| Item::Footprint(part(&s, n))).to_vec();
        shoot("group", size, light, &mut s, Some(Pt::mm(17.0, 8.0)), 0);
        tools::start(&mut s, "measure");
        s.board.draft = vec![Pt::mm(10.0, 10.0), Pt::mm(24.0, 20.0)];
        shoot("measure", size, light, &mut s, Some(Pt::mm(24.0, 20.0)), 0);
        s.run(
            "board.outline",
            json!({"width": 30_000_000, "height": 20_000_000}),
        );
        tools::start(&mut s, "zone");
        s.board.draft = vec![Pt::mm(3.0, 3.0), Pt::mm(25.0, 3.0), Pt::mm(25.0, 16.0)];
        local(|l| l.left.tab = left::Shown::Checks);
        shoot("zone", size, light, &mut s, Some(Pt::mm(4.0, 17.0)), 1);
        tools::start(&mut s, "select");
        let wide = json!({"width": [300_000, 500_000, 2_000_000], "clearance": 250_000});
        s.run(
            "class.set",
            json!({"name": "Power", "nets": ["in", "out"], "limits": wide}),
        );
        s.run(
            "rule.set",
            json!({"name": "Everything", "scope": "All", "limits": wide}),
        );
        let ring = json!({"Area": [Pt::mm(12.0, 4.0), Pt::mm(24.0, 4.0), Pt::mm(24.0, 12.0)]});
        s.run(
            "rule.set",
            json!({"name": "Fine pitch", "scope": ring, "limits": {"clearance": 150_000}}),
        );
        let q = json!({"at": Pt::mm(20.0, 10.0), "net": "in", "finish": {"front": "open", "hole": "capped"}});
        let id = s.run("route.via", q).unwrap()["id"].clone();
        s.board.selected = vec![Item::Via(serde_json::from_value(id).unwrap())];
        shoot("via", size, light, &mut s, None, 1);
        s.board.selected.clear();
        shoot("board", size, light, &mut s, None, 1);
        rules::open_classes();
        shoot("classes", size, light, &mut s, None, 2);
        for (name, w) in [
            ("rules", Window::Rules),
            ("stackup", Window::Stackup),
            ("output", Window::Output),
        ] {
            local(|l| l.window = Some(w));
            shoot(name, size, light, &mut s, None, 2);
        }
    }
}
