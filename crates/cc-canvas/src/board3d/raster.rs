//! Triangle rasteriser with a depth buffer. Orthographic, so every value is linear over a triangle.
use egui::{Color32, ColorImage};

/// Rows per job; small enough for the buffers to stay in the cache.
const BAND: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    /// Textured plane: 0 front, 1 back, from 2 on the inner copper layers.
    Face(usize),
    Laminate,
    Metal,
    Solid(Color32),
}
#[derive(Clone, Copy, Debug)]
pub struct Tri {
    /// Millimetres from the centre of the board: x right, y up, z towards the front side.
    pub at: [[f32; 3]; 3],
    /// Texel position, only for `Paint::Face`.
    pub uv: [[f32; 2]; 3],
    pub paint: Paint,
}
/// Texel flags of one side. A texel without `BOARD` is a hole.
pub struct Mask {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}
pub const BOARD: u8 = 1;
pub const COPPER: u8 = 2;
pub const OPEN: u8 = 4;
pub const SILK: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    /// Indexed by the texel flags.
    pub face: [Color32; 16],
    pub laminate: Color32,
    pub metal: Color32,
    pub inner: [Color32; 6],
    /// How much of what lies behind the laminate shows; 0 is a normal board.
    pub clear: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    /// Pixels per millimetre.
    pub scale: f32,
    /// The point of the view plane (mm, y up) in the middle of the image.
    pub pan: [f32; 2],
}
impl Camera {
    /// Right, up and towards the viewer, in mm.
    pub fn turn(&self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        let ((sy, cy), (sp, cp)) = (self.yaw.sin_cos(), self.pitch.sin_cos());
        let (x, y) = (x * cy - y * sy, x * sy + y * cy);
        [x, y * cp + z * sp, z * cp - y * sp]
    }
}

struct Flat {
    /// x, y, depth, u, v
    v: [[f32; 5]; 3],
    top: f32,
    bottom: f32,
    side: Option<usize>,
    colors: [Color32; 16],
    /// Tints what is behind it instead of covering it.
    glass: bool,
}
fn shade(c: Color32, k: f32) -> Color32 {
    let f = |v: u8| (f32::from(v) * k).min(255.0) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}
fn flatten(t: &Tri, cam: &Camera, c: &Colors, size: [usize; 2], ss: f32) -> Option<Flat> {
    let p = t.at.map(|p| cam.turn(p));
    let d = |i: usize, k: usize| p[i][k] - p[0][k];
    let n = [
        d(1, 1) * d(2, 2) - d(1, 2) * d(2, 1),
        d(1, 2) * d(2, 0) - d(1, 0) * d(2, 2),
        d(1, 0) * d(2, 1) - d(1, 1) * d(2, 0),
    ];
    let len = n.iter().map(|v| v * v).sum::<f32>().sqrt();
    if len <= 0.0 || (n[2] / len).abs() < 1e-4 {
        return None; // degenerate or seen edge-on
    }
    // The light stands above the viewer's left shoulder; the visible side always faces the viewer.
    let dot = (n[0] * -0.35 + n[1] * 0.5 + n[2] * 0.79) / len * n[2].signum();
    let k = 0.7 + 0.32 * dot.max(0.0);
    let (side, base) = match t.paint {
        Paint::Face(i @ 0..2) => (Some(i), c.face),
        Paint::Face(i) => (Some(i), [c.inner[(i - 2) % c.inner.len()]; 16]),
        Paint::Laminate => (None, [c.laminate; 16]),
        Paint::Metal => (None, [c.metal; 16]),
        Paint::Solid(c) => (None, [c; 16]),
    };
    let mid = size.map(|v| v as f32 * 0.5);
    let v = [0, 1, 2].map(|i| {
        [
            ((p[i][0] - cam.pan[0]) * cam.scale + mid[0]) * ss,
            (mid[1] - (p[i][1] - cam.pan[1]) * cam.scale) * ss,
            p[i][2],
            t.uv[i][0],
            t.uv[i][1],
        ]
    });
    let ys = v.map(|q| q[1]);
    Some(Flat {
        v,
        top: ys[0].min(ys[1]).min(ys[2]),
        bottom: ys[0].max(ys[1]).max(ys[2]),
        side,
        colors: base.map(|c| shade(c, k)),
        glass: c.clear > 0.0 && t.paint == Paint::Laminate,
    })
}

/// Draws one triangle into a band that starts at row `y0`.
fn fill(t: &Flat, masks: &[Mask], y0: usize, w: usize, to: &mut Buffers) {
    // Without a transparent board there is no glass buffer.
    let clear = !to.glass.is_empty();
    let rows = to.depth.len() / w;
    if t.bottom < y0 as f32 || t.top > (y0 + rows) as f32 {
        return;
    }
    let [a, b, c] = t.v;
    let det = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
    // Change of value `k` per pixel to the right and per pixel down.
    let dx = |k: usize| ((b[k] - a[k]) * (c[1] - a[1]) - (c[k] - a[k]) * (b[1] - a[1])) / det;
    let dy = |k: usize| ((c[k] - a[k]) * (b[0] - a[0]) - (b[k] - a[k]) * (c[0] - a[0])) / det;
    let g = [2, 3, 4].map(|k| (a[k], dx(k), dy(k)));
    if !g.iter().all(|g| g.1.is_finite() && g.2.is_finite()) {
        return;
    }
    let row = |y: f32| ((y - y0 as f32 - 0.5).ceil().max(0.0) as usize).min(rows);
    for r in row(t.top)..row(t.bottom) {
        let y = (y0 + r) as f32 + 0.5;
        let (mut l, mut h) = (f32::MAX, f32::MIN);
        for (p, q) in [(a, b), (b, c), (c, a)] {
            if (p[1] <= y) != (q[1] <= y) {
                let x = p[0] + (q[0] - p[0]) * (y - p[1]) / (q[1] - p[1]);
                (l, h) = (l.min(x), h.max(x));
            }
        }
        let col = |x: f32| ((x - 0.5).ceil().max(0.0) as usize).min(w);
        let (l, h) = (col(l), col(h));
        if l >= h {
            continue;
        }
        let from = [0, 1, 2].map(|i| {
            let (v, dx, dy) = g[i];
            v + dx * (l as f32 + 0.5 - a[0]) + dy * (y - a[1])
        });
        let span = r * w + l..r * w + h;
        let line = to.color[span.clone()].iter_mut();
        let line = line.zip(&mut to.depth[span.clone()]).enumerate();
        for (n, (px, z)) in line {
            let i = n as f32;
            let d = from[0] + g[0].1 * i;
            if d <= *z {
                continue;
            }
            let mut glass = |color: Color32| {
                if let Some(q) = to.glass.get_mut(span.start + n).filter(|q| q.0 < d) {
                    *q = (d, color);
                }
            };
            if t.glass {
                glass(t.colors[0]);
                continue;
            }
            let flags = match t.side {
                None => 0,
                Some(s) => {
                    let m = &masks[s];
                    let u = ((from[1] + g[1].1 * i) as usize).min(m.width - 1);
                    let v = ((from[2] + g[2].1 * i) as usize).min(m.height - 1);
                    let f = m.data[v * m.width + u];
                    // An inner layer is only its copper.
                    if f & (if s < 2 { BOARD } else { COPPER }) == 0 {
                        continue;
                    }
                    if clear && s < 2 && f & (COPPER | SILK) == 0 {
                        glass(t.colors[usize::from(f & 15)]);
                        continue;
                    }
                    f
                }
            };
            *px = t.colors[usize::from(flags & 15)];
            *z = d;
        }
    }
}

#[derive(Default)]
struct Buffers {
    color: Vec<Color32>,
    depth: Vec<f32>,
    /// The nearest glass of each sample; empty when the board is not transparent.
    glass: Vec<(f32, Color32)>,
}

/// `ss` samples per pixel in each direction. The background stays transparent.
pub fn render(
    tris: impl Iterator<Item = Tri>,
    masks: &[Mask],
    cam: &Camera,
    colors: &Colors,
    size: [usize; 2],
    ss: usize,
) -> ColorImage {
    let mut out = ColorImage::filled(size, Color32::TRANSPARENT);
    let (w, ss) = (size[0], ss.max(1));
    if w == 0 || size[1] == 0 || masks.iter().any(|m| m.data.is_empty()) {
        return out;
    }
    let flat: Vec<Flat> = tris
        .filter_map(|t| flatten(&t, cam, colors, size, ss as f32))
        .collect();
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let mut jobs: Vec<Vec<(usize, &mut [Color32])>> = (0..threads).map(|_| Vec::new()).collect();
    for (i, band) in out.pixels_mut().chunks_mut(w * BAND).enumerate() {
        jobs[i % threads].push((i * BAND * ss, band));
    }
    let wide = w * ss;
    std::thread::scope(|s| {
        for job in jobs.into_iter().filter(|j| !j.is_empty()) {
            let flat = &flat;
            s.spawn(move || {
                let mut to = Buffers::default();
                for (y0, band) in job {
                    let len = band.len() * ss * ss;
                    to.color.clear();
                    to.color.resize(len, Color32::TRANSPARENT);
                    to.depth.clear();
                    to.depth.resize(len, f32::MIN);
                    to.glass.clear();
                    if colors.clear > 0.0 {
                        to.glass.resize(len, (f32::MIN, Color32::TRANSPARENT));
                    }
                    for t in flat {
                        fill(t, masks, y0, wide, &mut to);
                    }
                    for ((c, z), g) in to.color.iter_mut().zip(&to.depth).zip(&to.glass) {
                        if g.0 > *z {
                            let back = c.gamma_multiply(colors.clear).to_array();
                            let tint = g.1.gamma_multiply(1.0 - colors.clear).to_array();
                            let [r, g, b, a] =
                                [0, 1, 2, 3].map(|k| back[k].saturating_add(tint[k]));
                            *c = Color32::from_rgba_premultiplied(r, g, b, a);
                        }
                    }
                    for (i, px) in band.iter_mut().enumerate() {
                        let first = i / w * ss * wide + i % w * ss;
                        let mut sum = [0_usize; 4];
                        for y in 0..ss {
                            for c in &to.color[first + y * wide..][..ss] {
                                for (s, v) in sum.iter_mut().zip(c.to_array()) {
                                    *s += usize::from(v);
                                }
                            }
                        }
                        let [r, g, b, a] = sum.map(|v| (v / (ss * ss)) as u8);
                        *px = Color32::from_rgba_premultiplied(r, g, b, a);
                    }
                }
            });
        }
    });
    out
}
