//! Pictures of the interface without a window, to look at while working on it:
//! `CC_PICTURES=<folder> cargo test -p cc-app --lib pictures -- --ignored`
use super::*;
use eframe::egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor, wgpu};
use egui::{Rect, Vec2, vec2};

pub struct Camera {
    device: wgpu::Device,
    queue: wgpu::Queue,
}
impl Camera {
    /// `None` without a graphics adapter.
    pub fn new() -> Option<Self> {
        let instance = wgpu::Instance::default();
        let adapter = wait(instance.request_adapter(&Default::default())).ok()?;
        let (device, queue) = wait(adapter.request_device(&Default::default())).ok()?;
        Some(Camera { device, queue })
    }
    /// Draws `passes` frames of `size` points at two pixels per point and writes the last one.
    pub fn shoot(
        &self,
        ctx: &egui::Context,
        size: Vec2,
        passes: u32,
        path: &std::path::Path,
        mut draw: impl FnMut(&mut egui::Ui, u32),
    ) {
        const SCALE: f32 = 2.0;
        let mut film = Film::new(self);
        for pass in 0..passes {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(f64::from(pass) * 0.2),
                focused: true,
                ..Default::default()
            };
            let view = input.viewports.entry(input.viewport_id).or_default();
            view.native_pixels_per_point = Some(SCALE);
            let out = ctx.run_ui(input, |ui| draw(ui, pass));
            film.expose(self, out);
        }
        film.write(self, ctx, size, SCALE, path);
    }
}
/// The textures so far and the shapes of the last frame.
pub struct Film {
    renderer: Renderer,
    shapes: Vec<egui::epaint::ClippedShape>,
}
impl Film {
    pub fn new(camera: &Camera) -> Self {
        let format = wgpu::TextureFormat::Rgba8Unorm;
        Film {
            renderer: Renderer::new(&camera.device, format, RendererOptions::default()),
            shapes: Vec::new(),
        }
    }
    pub fn expose(&mut self, camera: &Camera, mut out: egui::FullOutput) {
        for (id, deltas) in &out.textures_delta.set {
            for delta in deltas {
                self.renderer
                    .update_texture(&camera.device, &camera.queue, *id, delta);
            }
        }
        out.textures_delta.clear();
        self.shapes = out.shapes;
    }
    pub fn write(
        &mut self,
        camera: &Camera,
        ctx: &egui::Context,
        size: Vec2,
        scale: f32,
        path: &std::path::Path,
    ) {
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let pixels = [(size.x * scale) as u32, (size.y * scale) as u32];
        let screen = ScreenDescriptor {
            size_in_pixels: pixels,
            pixels_per_point: scale,
        };
        let last = ctx.tessellate(self.shapes.clone(), scale);
        let extent = wgpu::Extent3d {
            width: pixels[0],
            height: pixels[1],
            depth_or_array_layers: 1,
        };
        let texture = camera.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let row = (pixels[0] * 4).next_multiple_of(256);
        let buffer = camera.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * pixels[1]),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = camera.device.create_command_encoder(&Default::default());
        self.renderer
            .update_buffers(&camera.device, &camera.queue, &mut encoder, &last, &screen);
        {
            let view = texture.create_view(&Default::default());
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.renderer
                .render(&mut pass.forget_lifetime(), &last, &screen);
        }
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            extent,
        );
        camera.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        camera
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let bytes = slice.get_mapped_range().unwrap();
        let rgba: Vec<u8> = bytes
            .chunks(row as usize)
            .flat_map(|line| &line[..pixels[0] as usize * 4])
            .copied()
            .collect();
        let size = [pixels[0] as usize, pixels[1] as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
        write_png(path, &image).unwrap();
    }
}
/// The futures of wgpu are ready at once on native systems.
fn wait<T>(f: impl Future<Output = T>) -> T {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}
fn context(light: bool) -> egui::Context {
    let ctx = egui::Context::default();
    cc_look::fonts::install(&ctx);
    theme(light).apply(&ctx);
    motion(&ctx, 0.0);
    ctx
}
fn app(light: bool) -> App {
    let session = cc_engine::Session::new(cc_model::samples::divider());
    let mut app = App::new(AppState::new(session), Store::open(None).0);
    app.s.prefs.light = light;
    app.s.chat.agents = Some(Vec::new());
    app
}

#[test]
#[ignore = "writes pictures to look at"]
fn pictures() {
    let dir = PathBuf::from(std::env::var("CC_PICTURES").expect("CC_PICTURES names the folder"));
    std::fs::create_dir_all(&dir).unwrap();
    let Some(camera) = Camera::new() else {
        println!("no graphics adapter");
        return;
    };
    let sizes = [vec2(1280.0, 720.0), vec2(1920.0, 1080.0)];
    for (light, name) in [(false, "dark"), (true, "light")] {
        for size in sizes {
            let shot = |what: &str, prepare: &mut dyn FnMut(&mut App)| {
                let (mut app, ctx) = (app(light), context(light));
                prepare(&mut app);
                let file = dir.join(format!("{what}-{name}-{}.png", size.x));
                camera.shoot(&ctx, size, 6, &file, |ui, _| app.draw(ui));
            };
            for (i, workspace) in ["schematic", "pcb", "simulate", "3d", "library"]
                .iter()
                .enumerate()
            {
                shot(workspace, &mut |app| app.workspace = i);
            }
            shot("start", &mut |app| {
                app.window = Some(Window::Start(vec![
                    ("/work/boards/motor-driver".into(), true),
                    ("/work/boards/usb-hub rev B".into(), true),
                    ("/Volumes/usb/old-amplifier".into(), false),
                ]));
            });
            shot("palette", &mut |app| {
                app.command("app.search");
                app.s.notice = None;
            });
            shot("toast", &mut |app| {
                app.s.chat.open = true;
                app.s.notice = Some("The project changed during the job, so the result was discarded. Run it again.".into());
                app.s.action = Some(("Run again", "route.auto"));
            });
            shot("unsaved", &mut |app| {
                app.window = Some(Window::Unsaved(Next::Close));
            });
            for page in 0..4 {
                shot(&format!("preferences{page}"), &mut |app| {
                    app.window = Some(Window::Preferences(preferences::Page::at(page)));
                    app.s.prefs.folders.symbols = vec!["/work/parts/symbols".into()];
                    app.s.libraries.detected = Some(cc_library::Folders {
                        symbols: vec!["/Applications/KiCad/symbols".into()],
                        footprints: vec!["/Applications/KiCad/footprints".into()],
                    });
                });
            }
        }
        let file = dir.join(format!("components-{name}.png"));
        let ctx = context(light);
        camera.shoot(&ctx, vec2(900.0, 720.0), 4, &file, components);
    }
}
fn components(ui: &mut egui::Ui, pass: u32) {
    use cc_ui::{shell, table, tree};
    let tk = Tokens::get(ui.ctx());
    ui.painter().rect_filled(ui.max_rect(), 0.0, tk.canvas);
    let status = [
        ("", "12 selected", shell::Tone::Plain),
        ("a", "2 errors", shell::Tone::Error),
        ("b", "4 warnings", shell::Tone::Warning),
        ("c", "Rules passed", shell::Tone::Good),
        ("", "Filling zones", shell::Tone::Busy),
        ("", "12.700, 25.400 mm", shell::Tone::Plain),
    ]
    .map(|(id, text, tone)| shell::Status {
        id: id.into(),
        text: text.into(),
        tone,
    });
    let red = Some(egui::Color32::from_rgb(214, 84, 76));
    let layers = [("F.Cu".to_owned(), red), ("B.Cu".to_owned(), red)];
    shell::status_bar(ui, &layers, &mut 0, &status);
    dock::left(ui, "l", |ui| {
        let row = |label: &str, icon: &str, depth, open, selected| tree::Row {
            id: label.into(),
            label: label.into(),
            icon: icon.into(),
            depth,
            open,
            visible: (depth == 1).then_some(label != "GND"),
            selected,
        };
        dock::title(ui, "Project", Some(12));
        dock::filter(ui, "Filter sheets, parts and nets", &mut String::new());
        ui.allocate_ui(vec2(ui.available_width(), 160.0), |ui| {
            tree::list(
                ui,
                &[
                    row("Sheets", "sheet", 0, Some(true), false),
                    row("Main", "sheet", 1, None, true),
                    row(
                        "Power supply with a very long name indeed",
                        "sheet",
                        1,
                        None,
                        false,
                    ),
                    row("Nets", "net", 0, Some(true), false),
                    row("GND", "net", 1, None, false),
                ],
            );
        });
        dock::section(ui, "Messages", |ui| {
            dock::note(ui, shell::Tone::Error, "Net VCC has no source.");
            dock::note(ui, shell::Tone::Warning, "Pin 3 of U1 is not connected.");
        });
        dock::section(ui, "Tracks", |ui| {
            dock::empty(
                ui,
                "No tracks yet. Route by hand or start the autorouter.",
                Some("Autoroute"),
            );
            shell::progress(ui, "Reading the libraries…");
        });
    });
    dock::right(ui, "r", |ui| {
        dock::title(ui, "R1", None);
        dock::section(ui, "Properties", |ui| {
            forms::text_row(ui, "Designator", &mut "R1".into());
            forms::number_row(ui, "Resistance", &mut Some(4700.0), "Ω");
            forms::number_row(ui, "Width", &mut None, "mm");
            forms::mixed_row(ui, "Net", &mut None);
            forms::choice_row(ui, "Footprint", &["R_0603_1608Metric"], &mut 0);
            forms::choice_row(ui, "Layer", &["Top"], &mut 9);
            forms::segmented_row(ui, "Side", &["Top", "Bottom"], &mut 0);
            forms::check_row(ui, "Locked", &mut true);
            forms::check_row(ui, "Not fitted", &mut false);
            forms::info_row(ui, "Part", "Resistor");
            ui.add_enabled_ui(false, |ui| {
                forms::check_row(ui, "Mirrored", &mut true);
                forms::text_row(ui, "Sheet", &mut "Main".into());
            });
        });
    });
    egui::Frame::NONE.inner_margin(16.0).show(ui, |ui| {
        ui.horizontal(|ui| {
            forms::push_button(ui, "Save", true);
            forms::push_button(ui, "Cancel", false);
            ui.add_enabled_ui(false, |ui| {
                forms::push_button(ui, "Save", true);
            });
            forms::icon_push(ui, "delete", "Delete");
        });
        ui.add_space(8.0);
        for side in [16.0, 20.0] {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                for name in cc_look::icons::names() {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
                    cc_look::icons::paint(ui, rect, name, tk.text);
                }
            });
            ui.add_space(12.0);
        }
        let columns = [("Net", false), ("Length", true)].map(|(title, number)| table::Column {
            title,
            share: 1.0,
            number,
        });
        let rows = [["VCC", "12.4"], ["GND", "104.25"], ["CLK", "8"]];
        let rows = rows.map(|r| r.map(String::from).to_vec());
        let id = egui::Id::unique(("cc_table", "nets"));
        if pass == 0 {
            ui.data_mut(|d| d.insert_temp(id, Some((1_usize, true))));
        }
        table::table(ui, "nets", &columns, &rows, Some(0));
    });
}
