//! Pictures to look at and frame times, with the installed part libraries:
//! `CC_PICTURES=<folder> cargo test --release -p cc-canvas pictures -- --ignored --nocapture`
use super::gpu::tests::{bytes, card, read_back, save};
use super::*;
use cc_model::*;
use std::time::{Duration, Instant};

/// Footprints on a board: id, place in mm, degrees, back.
fn board(w: f64, h: f64, parts: &[(&str, f64, f64, i32, bool)]) -> Project {
    let dir = std::env::temp_dir().join("cc-board3d-index.json");
    let folders = cc_library::Folders::detect();
    let index = cc_library::Index::open(&folders, &dir, &Default::default()).unwrap();
    let mut p = samples::divider();
    let b = p.board.as_mut().unwrap();
    b.footprints.clear();
    let c = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| Pt::mm(x, y));
    let side = |i: usize| Drawing {
        layer: EDGE,
        width: Nm::mm(0.1),
        kind: DrawingKind::Seg(Seg::Line {
            a: c[i],
            b: c[(i + 1) % 4],
        }),
    };
    b.outline = (0..4).map(side).collect();
    let mut known = std::collections::HashMap::new();
    for (i, (id, x, y, deg, back)) in parts.iter().enumerate() {
        let read = || index.footprint(id).unwrap_or_else(|e| panic!("{id}: {e}"));
        let footprint = known.entry(*id).or_insert_with(read).clone();
        let placed = Placed {
            symbol: Some(SymbolId(i as u128 + 1)),
            designator: format!("U{}", i + 1),
            footprint,
            at: Pt::mm(*x, *y),
            rot: Angle(deg * 1000),
            back: *back,
            locked: false,
            nets: Default::default(),
            not_fitted: Default::default(),
            value: String::new(),
        };
        b.footprints.insert(FootprintId(i as u128), placed);
    }
    p
}
/// Draws until all models are there and prints how long a frame of the resting and of the turning view takes.
fn draw(
    p: &Arc<Project>,
    size: [f32; 2],
    card: Option<&RenderState>,
    set: impl Fn(&mut State),
) -> egui::ColorImage {
    let ctx = egui::Context::default();
    let last = std::cell::RefCell::new(None);
    // The time of the frame on the CPU, and until the graphics card is done.
    let frame = |s: &mut State, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size.into())),
            max_texture_side: Some(8192),
            events,
            ..Default::default()
        };
        let start = Instant::now();
        let mut out = ctx.run_ui(input, |ui| show(ui, p, s));
        let ours = start.elapsed().as_secs_f64() * 1e3;
        if let Some(c) = card {
            let all = wgpu::PollType::wait_indefinitely();
            c.device.poll(all).unwrap();
        }
        let ms = start.elapsed().as_secs_f64() * 1e3;
        for d in out.textures_delta.set.iter().flat_map(|d| d.1) {
            let egui::ImageData::Color(i) = d.image.clone();
            if i.height() == size[1] as usize {
                *last.borrow_mut() = Some(i);
            }
        }
        out.textures_delta.clear();
        [ours, ms]
    };
    let mut s = State {
        locate: Some(cc_library::model_file),
        gpu: card.cloned(),
        ..State::default()
    };
    set(&mut s);
    let start = Instant::now();
    let first = frame(&mut s, vec![])[1];
    while s.notes.contains(&LOADING) {
        std::thread::sleep(Duration::from_millis(5));
        frame(&mut s, vec![]);
        assert!(start.elapsed().as_secs() < 60);
    }
    let loaded = start.elapsed().as_secs_f64() * 1e3;
    // The finer bodies.
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(50));
        frame(&mut s, vec![]);
    }
    let view = (s.yaw, s.pitch, s.pan);
    let at = |i: usize| Pos2::new(size[0] / 2.0 + i as f32, size[1] / 2.0);
    let press = |pressed| egui::Event::PointerButton {
        pos: at(0),
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(&mut s, vec![egui::Event::PointerMoved(at(0)), press(true)]);
    let turn = |i: usize| frame(&mut s, vec![egui::Event::PointerMoved(at(i * 8))]);
    let mut turning: Vec<[f64; 2]> = (1..45).map(turn).skip(3).collect();
    turning.sort_by(|a, b| a[1].total_cmp(&b[1]));
    frame(&mut s, vec![press(false)]);
    (s.yaw, s.pitch, s.pan) = view;
    frame(&mut s, vec![]);
    let mut resting: Vec<f64> = (0..5)
        .map(|_| {
            s.zoom *= 1.00001;
            frame(&mut s, vec![])[1]
        })
        .collect();
    resting.sort_by(f64::total_cmp);
    let shown = &s.cache.shown.as_ref().unwrap().1;
    let real: usize = shown.real.iter().map(|p| p.body.tris.len()).sum();
    let board = s.cache.scene.as_ref().unwrap().2.tris.len();
    let [ours, all] = turning[turning.len() / 2];
    println!(
        "{} {size:?}: {} + {real} + {board} triangles; first {first:.0} ms, models after {loaded:.0} ms; \
         resting {:.1} ms; turning {all:.1} ms ({ours:.1} on the CPU), slowest {:.1}; {:?}; {} collisions, over {:?}, in the board {:?}",
        if card.is_some() { "GPU" } else { "CPU" },
        shown.simple.len(),
        resting[2],
        turning[turning.len() - 1][1],
        s.notes,
        s.report.touching.len(),
        s.report.over,
        s.report.sunk,
    );
    if let Some(c) = card {
        assert!(s.cache.refused.is_none(), "the card refused the picture");
        let used = bytes(&s.cache.gpu.as_ref().unwrap().lock().unwrap());
        println!("{:.1} MB in buffers", used as f64 / 1e6);
        return read_back(c, &s.picture().unwrap());
    }
    let image = last.borrow_mut().take().unwrap();
    Arc::unwrap_or_clone(image)
}
/// The same view with both renderers.
fn both(name: &str, p: &Arc<Project>, size: [f32; 2], set: impl Fn(&mut State)) {
    for (kind, card) in [("cpu", None), ("gpu", card())] {
        let i = draw(p, size, card.as_ref(), &set);
        save(&format!("{name}-{kind}.png"), &i);
    }
}
const PARTS: [&str; 6] = [
    "Resistor_SMD:R_0805_2012Metric",
    "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
    "Package_QFP:LQFP-48_7x7mm_P0.5mm",
    "Connector_USB:USB_C_Receptacle_GCT_USB4105-xx-A_16P_TopMnt_Horizontal",
    "Connector_PinHeader_2.54mm:PinHeader_1x06_P2.54mm_Vertical",
    "Capacitor_THT:CP_Radial_D8.0mm_P3.50mm",
];
/// Many parts in rows of `wide`.
fn many(count: usize, wide: usize) -> Arc<Project> {
    let at = |i: usize| {
        (
            PARTS[[0, 0, 0, 1, 1, 2, 5, 4, 3, 0][i % 10]],
            8.0 + 11.0 * (i % wide) as f64,
            10.0 + 16.0 * (i / wide) as f64,
            90 * (i / wide) as i32,
            i.is_multiple_of(7),
        )
    };
    let parts: Vec<_> = (0..count).map(at).collect();
    let size = (11.0 * wide as f64 + 8.0, 16.0 * (count / wide) as f64 + 8.0);
    Arc::new(board(size.0, size.1, &parts))
}
#[test]
#[ignore = "writes pictures to look at"]
fn single_parts() {
    for id in PARTS {
        let p = Arc::new(board(14.0, 14.0, &[(id, 7.0, 7.0, 0, false)]));
        let name = id.split(':').nth(1).unwrap();
        both(&format!("part-{name}"), &p, [900.0, 700.0], |s| {
            s.look(0.5, 0.95)
        });
    }
}
#[test]
#[ignore = "writes pictures to look at"]
fn whole_boards() {
    let mut parts = Vec::new();
    for (i, id) in PARTS.into_iter().enumerate() {
        let x = 12.0 + 16.0 * i as f64;
        parts.push((id, x, 12.0, 0, false));
        parts.push((id, x, 32.0, 30 * i as i32, false));
        parts.push((id, x, 52.0, 30 * i as i32, true));
    }
    let switch = "Button_Switch_THT:SW_DIP_SPSTx03_Slide_6.7x9.18mm_W7.62mm_P2.54mm_LowProfile";
    parts.push((switch, 12.0, 66.0, 0, false));
    parts.push((switch, 72.0, 66.0, 45, true));
    let mut p = board(104.0, 84.0, &parts);
    // Every kind of motion at once, to compare the order of the turns.
    let all = &mut p.board.as_mut().unwrap().footprints;
    let m = &mut all.get_mut(&FootprintId(3)).unwrap().footprint.models[0];
    (m.offset, m.scale, m.rotate) = ([1.0, 2.0, 3.0], [1.0, 2.0, 1.0], [20.0, 40.0, 60.0]);
    views("whole", &Arc::new(p));
}
/// The project in `CC_PROJECT`, also as a file for `kicad-cli pcb render`.
#[test]
#[ignore = "writes pictures to look at"]
fn project() {
    let dir = std::env::var("CC_PROJECT").expect("CC_PROJECT names the folder");
    views(
        "project",
        &Arc::new(cc_model::io::load(dir.as_ref()).unwrap()),
    );
}
fn views(name: &str, p: &Arc<Project>) {
    let dir = std::path::PathBuf::from(std::env::var("CC_PICTURES").unwrap());
    let text = cc_kicad::write_pcb(p).unwrap();
    std::fs::write(dir.join(format!("{name}.kicad_pcb")), text).unwrap();
    let size = [1600.0, 1200.0];
    for (view, yaw, pitch) in [("front", 0.0, 0.0), ("back", PI, PI), ("iso", 0.5, 0.95)] {
        both(&format!("{name}-{view}"), p, size, |s| s.look(yaw, pitch));
    }
    both(&format!("{name}-glass"), p, size, |s| {
        s.look(0.5, 0.95);
        s.transparent = true;
    });
    both(&format!("{name}-close"), p, size, |s| {
        s.look(0.5, 0.95);
        (s.fit, s.zoom) = (false, 8.0);
    });
}
/// Every finish of a via, one that ends inside, a cut-out under a part, and one that is not fitted.
#[test]
#[ignore = "writes pictures to look at"]
fn vias() {
    let part = |x, y| (PARTS[1], x, y, 0, false);
    let mut p = board(24.0, 16.0, &[part(6.0, 11.0), part(17.0, 11.0)]);
    let b = p.board.as_mut().unwrap();
    b.footprints.get_mut(&FootprintId(1)).unwrap().symbol = None;
    b.footprints.get_mut(&FootprintId(1)).unwrap().not_fitted = true;
    let kind = DrawingKind::Circle {
        c: Pt::mm(8.5, 11.0),
        r: Nm::mm(1.0),
    };
    let width = Nm(0);
    let layer = EDGE;
    b.drawings = [(ShapeId(1), Drawing { layer, width, kind })].into();
    b.tracks.clear();
    b.vias.clear();
    let holes = [Hole::Empty, Hole::Plugged, Hole::Filled, Hole::Capped];
    for (row, front) in [Cover::Covered, Cover::Open].into_iter().enumerate() {
        for (i, hole) in holes.into_iter().chain([Hole::Empty; 2]).enumerate() {
            let via = Via {
                net: None,
                at: Pt::mm(3.0 + 3.6 * i as f64, 2.5 + 3.0 * row as f64),
                size: Nm::mm(1.8),
                drill: Nm::mm(1.0),
                from: if i == 5 { LayerId(1) } else { F_CU },
                to: if i >= 4 {
                    LayerId(2 - (i == 4) as u16)
                } else {
                    B_CU
                },
                locked: false,
                finish: ViaFinish {
                    front: Some(front),
                    back: None,
                    hole: Some(hole),
                },
            };
            b.vias.insert(ViaId((row * 6 + i) as u128), via);
        }
    }
    let layer = |id, kind, um: i64| Layer {
        id: LayerId(id),
        name: String::new(),
        kind,
        thickness: Nm(um * 1000),
        epsilon_r: None,
    };
    b.layers
        .retain(|l| ![LayerKind::Copper, LayerKind::Dielectric].contains(&l.kind));
    for (i, id) in [0, 1, 2, 31].into_iter().enumerate() {
        b.layers.push(layer(id, LayerKind::Copper, 35));
        if i < 3 {
            b.layers.push(layer(50 + id, LayerKind::Dielectric, 480));
        }
    }
    views("vias", &Arc::new(p));
}
#[test]
#[ignore = "measures"]
fn large_boards() {
    let p = many(200, 20);
    both("many", &p, [1600.0, 1000.0], |s| s.look(0.5, 0.95));
    both("many-dense", &p, [3200.0, 2000.0], |s| s.look(0.5, 0.95));
    let p = many(2000, 50);
    both("huge", &p, [1600.0, 1000.0], |s| s.look(0.5, 0.95));
    both("huge-dense", &p, [3200.0, 2000.0], |s| s.look(0.5, 0.95));
}
