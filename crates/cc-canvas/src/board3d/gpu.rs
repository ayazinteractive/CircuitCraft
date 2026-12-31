//! The same picture on the graphics card. The flags of a face live in the stencil buffer: the areas of the
//! board set and clear them in order, then one quad per combination of flags paints the face. Nothing on the
//! face is a texture, so it is sharp at any zoom.
use super::models::Body;
use super::raster::{BOARD, COPPER, Camera, Colors, OPEN, Paint, SILK, Tri};
use super::scene::{Scene, Shown};
use egui::{Color32, TextureId};
use egui_wgpu::RenderState;
use egui_wgpu::wgpu::{self, util::DeviceExt as _};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
const SAMPLES: u32 = 4;
/// Edges appear between these scales, in pixels per mm; on a whole board they would only darken it.
const EDGES: [f32; 2] = [10.0, 40.0];

/// Position, direction and color; the fourth byte of the color is the gloss.
type Vertex = [u32; 5];
struct Mesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    lines: wgpu::Buffer,
    count: u32,
    line_count: u32,
}
struct Draw {
    mesh: Arc<Mesh>,
    /// Places in the instance buffer.
    range: std::ops::Range<u32>,
}
struct Area {
    set: u8,
    mask: u8,
    vertices: wgpu::Buffer,
    count: u32,
}
/// A face or an inner layer: its areas and the quad around the board.
struct Sheet {
    areas: Vec<Area>,
    quad: wgpu::Buffer,
}
struct Board {
    scene: Arc<Scene>,
    sheets: Vec<Sheet>,
    /// Two triangles for every four corners.
    quads: wgpu::Buffer,
    /// The walls of plated holes, and the cut laminate.
    metal: Arc<Mesh>,
    laminate: Arc<Mesh>,
    colors: [Color32; 2],
}
struct Parts {
    shown: Arc<Shown>,
    draws: Vec<Draw>,
    instances: wgpu::Buffer,
    /// Shadows on the front, then on the back.
    shadows: wgpu::Buffer,
    split: [u32; 2],
}
struct Target {
    size: [u32; 2],
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    image: wgpu::Texture,
    id: TextureId,
}
struct Pipelines {
    wipe: wgpu::RenderPipeline,
    /// By the flags they may change.
    areas: HashMap<u8, wgpu::RenderPipeline>,
    cover: [wgpu::RenderPipeline; 3],
    body: [wgpu::RenderPipeline; 3],
    edge: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
}
/// Every pipeline of a triple: opaque; only the depth of glass; the glass itself.
const SOLID: usize = 0;
const NEAREST: usize = 1;
const GLASS: usize = 2;

pub struct Gpu {
    state: RenderState,
    lost: Arc<AtomicBool>,
    module: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    pipelines: Pipelines,
    /// One part at the place it was built for.
    one: wgpu::Buffer,
    target: Option<Target>,
    board: Option<Board>,
    parts: Option<Parts>,
    /// Bodies on the card.
    models: Vec<(Arc<Body>, Arc<Mesh>)>,
}

fn bits(v: [f32; 3]) -> [u32; 3] {
    // No negative zero, so equal corners have equal bits.
    v.map(|v| (v + 0.0).to_bits())
}
/// 127 long; the direction of the triangle where none is given.
fn direction(n: [f32; 3], flat: [f32; 3]) -> [i8; 3] {
    let len = |v: [f32; 3]| v.iter().map(|v| v * v).sum::<f32>().sqrt();
    let n = if len(n) > 0.0 { n } else { flat };
    let k = 127.0 / len(n).max(f32::MIN_POSITIVE);
    n.map(|v| (v * k).round() as i8)
}
fn flat([a, b, c]: [[f32; 3]; 3]) -> [f32; 3] {
    let d = |p: [f32; 3], k: usize| p[k] - a[k];
    let n = |i: usize, j: usize| d(b, i) * d(c, j) - d(b, j) * d(c, i);
    [n(1, 2), n(2, 0), n(0, 1)]
}
/// Corners used once each, and the edges where the surface has a kink.
#[derive(Default)]
struct Builder {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    known: HashMap<Vertex, u32>,
    /// The directions at the ends of an edge, until its second triangle comes.
    open: HashMap<[[u32; 3]; 2], [[i8; 3]; 2]>,
    lines: Vec<[u32; 3]>,
}
impl Builder {
    fn add(&mut self, at: [[f32; 3]; 3], normal: [[i8; 3]; 3], color: [u8; 4], edges: bool) {
        let p = at.map(bits);
        for (p, n) in p.iter().zip(normal) {
            let n = u32::from_le_bytes([n[0] as u8, n[1] as u8, n[2] as u8, 0]);
            let v = [p[0], p[1], p[2], n, u32::from_le_bytes(color)];
            let new = self.vertices.len() as u32;
            let i = *self.known.entry(v).or_insert(new);
            if i == new {
                self.vertices.push(v);
            }
            self.indices.push(i);
        }
        if !edges {
            return;
        }
        for i in 0..3 {
            let j = (i + 1) % 3;
            let (a, b) = if p[i] <= p[j] { (i, j) } else { (j, i) };
            let (key, n) = ([p[a], p[b]], [normal[a], normal[b]]);
            match self.open.remove(&key) {
                Some(other) => {
                    // Simple shapes have no order of corners, so both senses count as the same direction.
                    let dot = |k: usize| {
                        let one = |i: usize| i32::from(n[k][i]) * i32::from(other[k][i]);
                        (0..3).map(one).sum::<i32>().abs()
                    };
                    const SAME: i32 = 127 * 127 * 9 / 10;
                    if dot(0) < SAME || dot(1) < SAME {
                        self.lines.extend(key);
                    }
                }
                None => {
                    self.open.insert(key, n);
                }
            }
        }
    }
    fn tri(&mut self, t: &Tri, color: Color32, gloss: u8, edges: bool) {
        let flat = flat(t.at);
        let n = t.normal.map(|n| direction(n, flat));
        self.add(t.at, n, [color.r(), color.g(), color.b(), gloss], edges);
    }
    fn body(b: &Body) -> Builder {
        let mut out = Builder::default();
        for t in &b.tris {
            let [red, green, blue] = t.color;
            out.add(t.at, t.normal, [red, green, blue, 26], true);
        }
        out
    }
    fn finish(self, device: &wgpu::Device) -> Arc<Mesh> {
        let buffer = |data: &[u8], usage| buffer(device, data, usage);
        Arc::new(Mesh {
            count: self.indices.len() as u32,
            line_count: self.lines.len() as u32,
            vertices: buffer(
                bytemuck::cast_slice(&self.vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: buffer(
                bytemuck::cast_slice(&self.indices),
                wgpu::BufferUsages::INDEX,
            ),
            lines: buffer(
                bytemuck::cast_slice(&self.lines),
                wgpu::BufferUsages::VERTEX,
            ),
        })
    }
}
fn buffer(device: &wgpu::Device, data: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    // Empty buffers cannot be bound.
    let contents = if data.is_empty() { &[0; 4] } else { data };
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("board3d"),
        contents,
        usage,
    })
}
/// Three rows of the place and the tint.
fn instance(at: &super::models::Affine, tint: Option<Color32>) -> [f32; 16] {
    let mut out = [0.0; 16];
    out[..12].copy_from_slice(at.as_flattened());
    if let Some(t) = tint {
        out[12..].copy_from_slice(&[t.r(), t.g(), t.b(), 128].map(|v| f32::from(v) / 255.0));
    }
    out
}
const HERE: super::models::Affine = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

/// What a pipeline does with depth and stencil.
struct Test {
    depth: wgpu::CompareFunction,
    write: bool,
    /// Compared bits, and bits written.
    stencil: (u32, u32),
}
fn pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    entries: (&str, Option<&str>),
    buffers: &[Option<wgpu::VertexBufferLayout>],
    topology: wgpu::PrimitiveTopology,
    test: Test,
) -> wgpu::RenderPipeline {
    let (read, write) = test.stencil;
    let face = wgpu::StencilFaceState {
        compare: if read > 0 {
            wgpu::CompareFunction::Equal
        } else {
            wgpu::CompareFunction::Always
        },
        pass_op: if write > 0 {
            wgpu::StencilOperation::Replace
        } else {
            wgpu::StencilOperation::Keep
        },
        ..wgpu::StencilFaceState::IGNORE
    };
    let blend = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
    let targets = |color: bool| {
        [Some(wgpu::ColorTargetState {
            format: COLOR,
            blend: Some(blend),
            write_mask: if color {
                wgpu::ColorWrites::ALL
            } else {
                wgpu::ColorWrites::empty()
            },
        })]
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("board3d"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(entries.0),
            compilation_options: Default::default(),
            buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(test.write),
            depth_compare: Some(test.depth),
            stencil: wgpu::StencilState {
                front: face,
                back: face,
                read_mask: read,
                write_mask: write,
            },
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: SAMPLES,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entries.1.unwrap_or("ink")),
            compilation_options: Default::default(),
            targets: &targets(entries.1.is_some()),
        }),
        multiview_mask: None,
        cache: None,
    })
}
const POINT: wgpu::VertexBufferLayout = wgpu::VertexBufferLayout {
    array_stride: 12,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![0 => Float32x3],
};
const INSTANCE: wgpu::VertexBufferLayout = wgpu::VertexBufferLayout {
    array_stride: 64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4],
};
const TRIANGLES: wgpu::PrimitiveTopology = wgpu::PrimitiveTopology::TriangleList;

impl Pipelines {
    fn new(
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
    ) -> Self {
        use wgpu::CompareFunction::{Always, Less, LessEqual};
        let make = |entries: (&str, Option<&str>), buffers: &[_], topology, test| {
            pipeline(device, module, layout, entries, buffers, topology, test)
        };
        let test = |depth, write, stencil| Test {
            depth,
            write,
            stencil,
        };
        let vertex = wgpu::VertexBufferLayout {
            array_stride: 20,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm8x4, 2 => Unorm8x4],
        };
        let kinds = |vs: &str, buffers: &[_], read: u32| {
            [
                (Some("solid"), LessEqual, true),
                (None, Less, true),
                (Some("glass"), LessEqual, false),
            ]
            .map(|(fs, depth, write)| {
                make((vs, fs), buffers, TRIANGLES, test(depth, write, (read, 0)))
            })
        };
        Pipelines {
            wipe: make(
                ("wipe", None),
                &[],
                TRIANGLES,
                test(Always, false, (0, 255)),
            ),
            areas: HashMap::new(),
            cover: kinds("cover", &[Some(POINT)], 15),
            body: kinds("body", &[Some(vertex), Some(INSTANCE)], 0),
            edge: make(
                ("edge", Some("ink")),
                &[Some(POINT), Some(INSTANCE)],
                wgpu::PrimitiveTopology::LineList,
                test(LessEqual, false, (0, 0)),
            ),
            shadow: make(
                ("shadow", Some("soft")),
                &[Some(wgpu::VertexBufferLayout {
                    array_stride: 32,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
                })],
                wgpu::PrimitiveTopology::TriangleStrip,
                test(LessEqual, false, (u32::from(BOARD), 0)),
            ),
        }
    }
}

/// Runs `f`; `None` if the graphics card refused something in it.
fn guarded<T>(device: &wgpu::Device, f: impl FnOnce() -> T) -> Option<T> {
    use wgpu::ErrorFilter::{Internal, OutOfMemory, Validation};
    let scopes = [Internal, OutOfMemory, Validation].map(|k| device.push_error_scope(k));
    let out = f();
    let mut fine = true;
    for scope in scopes.into_iter().rev() {
        let mut found = std::pin::pin!(scope.pop());
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        // Ready at once on native systems.
        fine &= matches!(found.as_mut().poll(&mut cx), std::task::Poll::Ready(None));
    }
    fine.then_some(out)
}

impl Gpu {
    pub fn new(state: &RenderState) -> Option<Gpu> {
        let device = &state.device;
        guarded(device, || {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("board3d"),
                source: wgpu::ShaderSource::Wgsl(include_str!("gpu.wgsl").into()),
            });
            let entries = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("board3d"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("board3d"),
                bind_group_layouts: &[Some(&entries)],
                immediate_size: 0,
            });
            let uniform = buffer(
                device,
                &[0; 27 * 16],
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            );
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("board3d"),
                layout: &entries,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                }],
            });
            let lost = Arc::new(AtomicBool::new(false));
            let flag = lost.clone();
            device.set_device_lost_callback(move |_, _| flag.store(true, Ordering::Relaxed));
            Gpu {
                lost,
                pipelines: Pipelines::new(device, &module, &layout),
                one: buffer(
                    device,
                    bytemuck::cast_slice(&instance(&HERE, None)),
                    wgpu::BufferUsages::VERTEX,
                ),
                module,
                layout,
                uniform,
                group,
                target: None,
                board: None,
                parts: None,
                models: Vec::new(),
                state: state.clone(),
            }
        })
    }
    pub fn works_on(&self, state: &RenderState) -> bool {
        // A lost device swallows errors; only its callback tells, and that runs in here.
        let polled = self.state.device.poll(wgpu::PollType::Poll).is_ok();
        polled && self.state.device == state.device && !self.lost.load(Ordering::Relaxed)
    }
    /// Draws the picture and returns its texture. `None`: this card cannot, use the other renderer.
    pub fn draw(
        &mut self,
        scene: &Arc<Scene>,
        shown: &Arc<Shown>,
        cam: &Camera,
        colors: &Colors,
        size: [usize; 2],
    ) -> Option<TextureId> {
        let device = self.state.device.clone();
        guarded(&device, || {
            let size = size.map(|v| v as u32);
            if self.target.as_ref().is_none_or(|t| t.size != size) {
                self.resize(size);
            }
            let metals = [colors.metal, colors.laminate];
            let same = |b: &Board| Arc::ptr_eq(&b.scene, scene) && b.colors == metals;
            if !self.board.as_ref().is_some_and(same) {
                self.upload_board(scene, metals);
            }
            if !self
                .parts
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(&p.shown, shown))
            {
                self.upload_parts(shown, scene.size[2] / 2.0);
            }
            self.look(scene, cam, colors, size);
            self.paint(cam, colors)
        })
        .flatten()
    }
    fn resize(&mut self, [width, height]: [u32; 2]) {
        let device = &self.state.device;
        let make = |format, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("board3d"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: usage | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
        };
        // On a card with tiles these never reach the memory.
        let passing = wgpu::TextureUsages::TRANSIENT_ATTACHMENT;
        let image = make(
            COLOR,
            1,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        );
        let view = image.create_view(&Default::default());
        let mut renderer = self.state.renderer.write();
        let filter = wgpu::FilterMode::Nearest;
        let id = match self.target.take() {
            Some(t) => {
                renderer.update_egui_texture_from_wgpu_texture(device, &view, filter, t.id);
                t.id
            }
            None => renderer.register_native_texture(device, &view, filter),
        };
        self.target = Some(Target {
            size: [width, height],
            color: make(COLOR, SAMPLES, passing).create_view(&Default::default()),
            depth: make(DEPTH, SAMPLES, passing).create_view(&Default::default()),
            image,
            id,
        });
    }
    fn upload_board(&mut self, scene: &Arc<Scene>, colors: [Color32; 2]) {
        let device = &self.state.device;
        let vertex = wgpu::BufferUsages::VERTEX;
        let faces = |i: usize| {
            let all = scene.tris.iter().chain(&scene.inner);
            let own = all.filter(move |t| t.paint == Paint::Face(i));
            own.flat_map(|t| t.at).collect::<Vec<_>>()
        };
        let sheet = |(i, areas): (usize, &Vec<super::scene::Area>)| Sheet {
            areas: areas
                .iter()
                .map(|a| Area {
                    set: a.set,
                    mask: a.set | a.clear,
                    vertices: buffer(device, bytemuck::cast_slice(&a.quads), vertex),
                    count: a.quads.len() as u32 * 6,
                })
                .collect(),
            quad: buffer(device, bytemuck::cast_slice(&faces(i)), vertex),
        };
        let sheets: Vec<Sheet> = scene.sheets.iter().enumerate().map(sheet).collect();
        let all = sheets.iter().flat_map(|s| &s.areas);
        let most = all.clone().map(|a| a.count / 6).max().unwrap_or(0);
        let quads: Vec<u32> = (0..most)
            .flat_map(|i| [0, 1, 2, 0, 2, 3].map(|k| i * 4 + k))
            .collect();
        for mask in all.map(|a| a.mask) {
            self.pipelines.areas.entry(mask).or_insert_with(|| {
                let test = Test {
                    depth: wgpu::CompareFunction::Always,
                    write: false,
                    stencil: (0, u32::from(mask)),
                };
                let entries = ("area", None);
                let (module, layout) = (&self.module, &self.layout);
                pipeline(
                    device,
                    module,
                    layout,
                    entries,
                    &[Some(POINT)],
                    TRIANGLES,
                    test,
                )
            });
        }
        let walls = |paint: Paint, color: Color32, gloss: u8| {
            let mut b = Builder::default();
            for t in scene.tris.iter().filter(|t| t.paint == paint) {
                b.tri(t, color, gloss, false);
            }
            b.finish(device)
        };
        self.board = Some(Board {
            scene: scene.clone(),
            sheets,
            quads: buffer(
                device,
                bytemuck::cast_slice(&quads),
                wgpu::BufferUsages::INDEX,
            ),
            metal: walls(Paint::Metal, colors[0], 90),
            laminate: walls(Paint::Laminate, colors[1], 0),
            colors,
        });
    }
    fn upload_parts(&mut self, shown: &Arc<Shown>, half: f32) {
        let device = &self.state.device;
        let mut simple = Builder::default();
        for t in &shown.simple {
            if let Paint::Solid(c) = t.paint {
                simple.tri(t, c, 26, true);
            }
        }
        let mut instances = vec![instance(&HERE, None)];
        let mut draws = vec![Draw {
            mesh: simple.finish(device),
            range: 0..1,
        }];
        let mut parts: Vec<&super::raster::Part> = shown.real.iter().collect();
        parts.sort_by_key(|p| Arc::as_ptr(&p.body) as usize);
        let mut models = Vec::new();
        for same in parts.chunk_by(|a, b| Arc::ptr_eq(&a.body, &b.body)) {
            let body = &same[0].body;
            let held = self.models.iter().find(|m| Arc::ptr_eq(&m.0, body));
            let mesh = held.map_or_else(|| Builder::body(body).finish(device), |m| m.1.clone());
            models.push((body.clone(), mesh.clone()));
            let first = instances.len() as u32;
            instances.extend(same.iter().map(|p| instance(&p.at, p.tint)));
            draws.push(Draw {
                mesh,
                range: first..instances.len() as u32,
            });
        }
        // What is hidden for a moment stays on the card as long as the board uses it.
        if !shown.real.is_empty() {
            self.models = models;
        }
        let mut shadows: Vec<[f32; 8]> = Vec::new();
        let mut split = [0; 2];
        for (side, front) in [(0, true), (1, false)] {
            // Two micrometres above the board.
            let z = (half + 0.002) * if front { 1.0 } else { -1.0 };
            let own = shown.bases.iter().filter(|b| b.2 == front);
            shadows.extend(own.map(|([x, y, w, h], [c, s], _)| [*x, *y, *w, *h, *c, *s, z, 0.0]));
            split[side] = shadows.len() as u32;
        }
        let vertex = wgpu::BufferUsages::VERTEX;
        self.parts = Some(Parts {
            shown: shown.clone(),
            draws,
            instances: buffer(device, bytemuck::cast_slice(&instances), vertex),
            shadows: buffer(device, bytemuck::cast_slice(&shadows), vertex),
            split,
        });
    }
    /// The camera and the colors.
    fn look(&self, scene: &Scene, cam: &Camera, colors: &Colors, size: [u32; 2]) {
        let axis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|a| cam.turn(a));
        let row = |k: usize| [axis[0][k], axis[1][k], axis[2][k], 0.0];
        let shown = self.parts.as_ref().map(|p| &p.shown);
        let bases = shown.into_iter().flat_map(|s| &s.simple);
        let high = bases.flat_map(|t| t.at).chain(
            shown
                .into_iter()
                .flat_map(|s| &s.real)
                .flat_map(super::raster::Part::corners),
        );
        let far = high
            .map(|p| p.iter().map(|v| v * v).sum::<f32>())
            .fold(0.0, f32::max)
            .sqrt()
            .max(scene.diagonal + scene.size[2]);
        let part = |k: f32| ((cam.scale - EDGES[0]) / (EDGES[1] - EDGES[0])).clamp(0.0, 1.0) * k;
        let byte = |c: Color32, gloss: f32| {
            let v = |v: u8| f32::from(v) / 255.0;
            [v(c.r()), v(c.g()), v(c.b()), gloss]
        };
        let mut data = vec![
            row(0),
            row(1),
            row(2),
            [
                cam.pan[0],
                cam.pan[1],
                2.0 * cam.scale / size[0] as f32,
                2.0 * cam.scale / size[1] as f32,
            ],
            [0.49 / far, 1.0 - colors.clear, part(0.4), 1.0 / cam.scale],
        ];
        // Metal shines, the mask a little; ink and laminate do not.
        let gloss = |i: usize| match () {
            () if i & usize::from(SILK) != 0 => 0.0,
            () if i & usize::from(OPEN | COPPER) == usize::from(OPEN | COPPER) => 0.3,
            () if i & usize::from(OPEN) != 0 => 0.0,
            () => 0.05,
        };
        data.extend(
            colors
                .face
                .iter()
                .enumerate()
                .map(|(i, c)| byte(*c, gloss(i))),
        );
        data.extend(colors.inner.iter().map(|c| byte(*c, 0.0)));
        self.state
            .queue
            .write_buffer(&self.uniform, 0, bytemuck::cast_slice(&data));
    }
    fn paint(&self, cam: &Camera, colors: &Colors) -> Option<TextureId> {
        let (target, board, parts) = (
            self.target.as_ref()?,
            self.board.as_ref()?,
            self.parts.as_ref()?,
        );
        let view = target.image.create_view(&Default::default());
        let mut encoder = self
            .state
            .device
            .create_command_encoder(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("board3d"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.color,
                depth_slice: None,
                resolve_target: Some(&view),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Discard,
                }),
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.group, &[]);
        let p = &self.pipelines;
        let near = usize::from(cam.turn([0.0, 0.0, 1.0])[2] < 0.0);
        let clear = colors.clear > 0.0;
        // The flags of a face seen through glass, and of those that cover.
        let bare = [BOARD, BOARD | OPEN];
        let printed = [COPPER, SILK, COPPER | OPEN, COPPER | SILK];
        let printed = printed
            .into_iter()
            .chain([OPEN | SILK, COPPER | OPEN | SILK])
            .map(|f| f | BOARD);
        let flags = |pass: &mut wgpu::RenderPass, i: usize| {
            pass.set_pipeline(&p.wipe);
            pass.set_stencil_reference(0);
            pass.draw(0..3, 0..1);
            pass.set_index_buffer(board.quads.slice(..), wgpu::IndexFormat::Uint32);
            for a in board.sheets.get(i).into_iter().flat_map(|s| &s.areas) {
                if let Some(own) = p.areas.get(&a.mask) {
                    pass.set_pipeline(own);
                    pass.set_stencil_reference(u32::from(a.set));
                    pass.set_vertex_buffer(0, a.vertices.slice(..));
                    pass.draw_indexed(0..a.count, 0, 0..1);
                }
            }
        };
        // `flag` is what the stencil must hold, `color` a place in the table of colors.
        let cover = |pass: &mut wgpu::RenderPass, kind: usize, i: usize, flag: u8, color: u32| {
            if let Some(s) = board.sheets.get(i) {
                pass.set_pipeline(&p.cover[kind]);
                pass.set_stencil_reference(u32::from(flag));
                pass.set_vertex_buffer(0, s.quad.slice(..));
                pass.draw(0..6, color..color + 1);
            }
        };
        let mesh = |pass: &mut wgpu::RenderPass, m: &Mesh, range: std::ops::Range<u32>| {
            if m.count > 0 {
                pass.set_vertex_buffer(0, m.vertices.slice(..));
                pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..m.count, 0, range);
            }
        };
        let bodies = |pass: &mut wgpu::RenderPass, edges: bool| {
            pass.set_pipeline(&p.body[SOLID]);
            pass.set_vertex_buffer(1, self.one.slice(..));
            mesh(pass, &board.metal, 0..1);
            pass.set_vertex_buffer(1, parts.instances.slice(..));
            for d in &parts.draws {
                mesh(pass, &d.mesh, d.range.clone());
            }
            if edges && cam.scale > EDGES[0] {
                pass.set_pipeline(&p.edge);
                for d in parts.draws.iter().filter(|d| d.mesh.line_count > 0) {
                    pass.set_vertex_buffer(0, d.mesh.lines.slice(..));
                    pass.draw(0..d.mesh.line_count, d.range.clone());
                }
            }
        };
        if !clear {
            flags(&mut pass, near);
            for f in bare.into_iter().chain(printed) {
                cover(&mut pass, SOLID, near, f, u32::from(f));
            }
            let range = [0..parts.split[0], parts.split[0]..parts.split[1]][near].clone();
            if !range.is_empty() {
                pass.set_pipeline(&p.shadow);
                pass.set_stencil_reference(u32::from(BOARD));
                pass.set_vertex_buffer(0, parts.shadows.slice(..));
                pass.draw(0..4, range);
            }
            pass.set_pipeline(&p.body[SOLID]);
            pass.set_vertex_buffer(1, self.one.slice(..));
            mesh(&mut pass, &board.laminate, 0..1);
            bodies(&mut pass, true);
        } else {
            flags(&mut pass, 1 - near);
            for f in printed.clone() {
                cover(&mut pass, SOLID, 1 - near, f, u32::from(f));
            }
            for i in 2..board.sheets.len() {
                flags(&mut pass, i);
                let color = 16 + (i - 2) % colors.inner.len();
                cover(&mut pass, SOLID, i, COPPER, color as u32);
            }
            bodies(&mut pass, true);
            flags(&mut pass, near);
            for f in printed {
                cover(&mut pass, SOLID, near, f, u32::from(f));
            }
            // First the nearest glass of every pixel, then only that one tints.
            for kind in [NEAREST, GLASS] {
                for f in bare {
                    cover(&mut pass, kind, near, f, u32::from(f));
                }
                pass.set_pipeline(&p.body[kind]);
                pass.set_vertex_buffer(1, self.one.slice(..));
                mesh(&mut pass, &board.laminate, 0..1);
            }
        }
        drop(pass);
        self.state.queue.submit([encoder.finish()]);
        Some(target.id)
    }
    /// The picture and its size, to read it back in tests.
    pub fn image(&self) -> Option<&wgpu::Texture> {
        self.target.as_ref().map(|t| &t.image)
    }
}
impl Drop for Gpu {
    fn drop(&mut self) {
        if let Some(t) = &self.target {
            self.state.renderer.write().free_texture(&t.id);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::*;
    use super::*;
    use cc_model::*;
    use egui_wgpu::{Renderer, RendererOptions};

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
    /// What eframe would hand over; `None` without a graphics adapter.
    pub fn card() -> Option<RenderState> {
        let instance = wgpu::Instance::default();
        let adapter = wait(instance.request_adapter(&Default::default())).ok()?;
        let (device, queue) = wait(adapter.request_device(&Default::default())).ok()?;
        let target_format = wgpu::TextureFormat::Rgba8Unorm;
        let renderer = Renderer::new(&device, target_format, RendererOptions::default());
        Some(RenderState {
            adapter,
            available_adapters: Vec::new(),
            instance,
            device,
            queue,
            target_format,
            renderer: Arc::new(egui::mutex::RwLock::new(renderer)),
        })
    }
    pub fn read_back(card: &RenderState, t: &wgpu::Texture) -> egui::ColorImage {
        let row = (t.width() * 4).next_multiple_of(256);
        let buffer = card.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * t.height()),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = card.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            t.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            t.size(),
        );
        card.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        let all = wgpu::PollType::wait_indefinitely();
        card.device.poll(all).unwrap();
        let bytes = slice.get_mapped_range().unwrap();
        let line = |l: &[u8]| l[..t.width() as usize * 4].to_vec();
        let rgba: Vec<u8> = bytes.chunks(row as usize).flat_map(line).collect();
        let size = [t.width() as usize, t.height() as usize];
        egui::ColorImage::from_rgba_premultiplied(size, &rgba)
    }
    /// The sample board with tracks, text, a slot of copper on an inner layer and a filled zone with a hole.
    fn board() -> Project {
        let mut p = samples::divider();
        let b = p.board.as_mut().unwrap();
        let square = |x: f64, y: f64, r: f64| {
            [(-r, -r), (r, -r), (r, r), (-r, r)]
                .map(|(a, c)| Pt::mm(x + a, y + c))
                .to_vec()
        };
        let area = Poly {
            outer: square(30.0, 8.0, 5.0),
            holes: vec![square(30.0, 8.0, 2.0)],
        };
        let zone = |l| Zone {
            net: None,
            layers: vec![l],
            outline: area.outer.clone(),
            priority: 0,
            keepout: false,
            fill: [(l, vec![area.clone()])].into(),
            filled_at: Some(1),
        };
        b.zones.insert(ZoneId(1), zone(F_CU));
        b.zones.insert(ZoneId(2), zone(B_CU));
        let text = |layer, y| Drawing {
            layer,
            width: Nm(0),
            kind: DrawingKind::Text {
                at: Pt::mm(20.0, y),
                text: "Board 3D".into(),
                height: Nm::mm(3.0),
                rot: Angle(0),
            },
        };
        b.drawings.insert(ShapeId(901), text(F_SILK, 26.0));
        b.drawings.insert(ShapeId(902), text(B_SILK, 26.0));
        p
    }
    fn shoot(
        p: &Arc<Project>,
        card: Option<&RenderState>,
        size: [f32; 2],
        set: impl Fn(&mut State),
    ) -> egui::ColorImage {
        let ctx = egui::Context::default();
        let mut s = State {
            gpu: card.cloned(),
            ..State::default()
        };
        set(&mut s);
        let mut last = None;
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size.into())),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| show(ui, p, &mut s));
            for d in out.textures_delta.set.iter().flat_map(|d| d.1) {
                let egui::ImageData::Color(i) = d.image.clone();
                if i.height() == size[1] as usize {
                    last = Some(Arc::unwrap_or_clone(i));
                }
            }
            out.textures_delta.clear();
        }
        match card {
            Some(c) => {
                assert!(s.cache.refused.is_none(), "the card refused the picture");
                read_back(c, &s.picture().unwrap())
            }
            None => last.unwrap(),
        }
    }
    pub fn save(name: &str, i: &egui::ColorImage) {
        use eframe::icon_data::IconDataExt as _;
        let Some(dir) = std::env::var_os("CC_PICTURES") else {
            return;
        };
        let over = |c: &Color32| Color32::from_gray(210).blend(*c).to_array();
        let png = egui::IconData {
            rgba: i.pixels().iter().flat_map(over).collect(),
            width: i.width() as u32,
            height: i.height() as u32,
        };
        let path = std::path::PathBuf::from(dir).join(name);
        std::fs::write(path, png.to_png_bytes().unwrap()).unwrap();
    }
    /// Bytes in the buffers of the board and the parts.
    pub fn bytes(g: &Gpu) -> u64 {
        let mesh = |m: &Mesh| m.vertices.size() + m.indices.size() + m.lines.size();
        let board = g.board.as_ref().map_or(0, |b| {
            let areas = b.sheets.iter().flat_map(|s| &s.areas);
            let areas: u64 = areas.map(|a| a.vertices.size()).sum();
            areas + b.quads.size() + mesh(&b.metal) + mesh(&b.laminate)
        });
        let parts = g.parts.as_ref().map_or(0, |p| {
            let own: u64 = p.draws.iter().map(|d| mesh(&d.mesh)).sum();
            own + p.instances.size() + p.shadows.size()
        });
        board + parts
    }
    #[test]
    fn a_lost_card_leaves_the_other_renderer() {
        let Some(card) = card() else {
            println!("no graphics adapter");
            return;
        };
        let (ctx, p) = (egui::Context::default(), Arc::new(board()));
        let mut s = State {
            gpu: Some(card.clone()),
            ..State::default()
        };
        let frame = |s: &mut State| {
            let mut out = ctx.run_ui(Default::default(), |ui| show(ui, &p, s));
            out.textures_delta.clear();
        };
        frame(&mut s);
        assert!(s.picture().is_some() && s.cache.frame.as_ref().unwrap().1.is_none());
        // The loss is told when the work that still runs is over.
        let all = wgpu::PollType::wait_indefinitely();
        card.device.poll(all).unwrap();
        card.device.destroy();
        s.yaw += 0.1;
        for _ in 0..3 {
            frame(&mut s);
        }
        assert!(s.picture().is_none() && s.cache.frame.as_ref().unwrap().1.is_some());
    }
    #[test]
    fn both_renderers_draw_the_same_picture() {
        let Some(card) = card() else {
            println!("no graphics adapter");
            return;
        };
        let p = Arc::new(board());
        for (name, yaw, pitch, clear) in [
            ("front", 0.0, 0.0, false),
            ("back", PI, PI, false),
            ("iso", 0.5, 0.95, false),
            ("below", 0.5, 2.3, false),
            ("glass", 0.5, 0.95, true),
        ] {
            let set = |s: &mut State| {
                s.look(yaw, pitch);
                s.transparent = clear;
            };
            let [a, b] = [None, Some(&card)].map(|c| shoot(&p, c, [600.0, 450.0], set));
            save(&format!("same-{name}-cpu.png"), &a);
            save(&format!("same-{name}-gpu.png"), &b);
            // The light differs a little, and so do the borders between colors.
            let far = |(a, b): (&Color32, &Color32)| {
                let (a, b) = (a.to_array(), b.to_array());
                (0..4).any(|k| a[k].abs_diff(b[k]) > 40)
            };
            let off = a
                .pixels()
                .iter()
                .zip(b.pixels())
                .filter(|p| far(*p))
                .count();
            let share = off as f32 / a.pixels().len() as f32;
            println!("{name}: {:.2} % differ", share * 100.0);
            assert!(share < 0.03, "{name}: {share}");
        }
    }
}
