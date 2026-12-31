//! Triangle rasteriser with a depth buffer. Orthographic, so every value is linear over a triangle.
use egui::{Color32, ColorImage};

/// Rows per job; small enough for the buffers to stay in the cache.
const BAND: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    /// Textured face of the board: 0 front, 1 back.
    Face(usize),
    Laminate,
    Metal,
    Body,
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
    pub body: Color32,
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
    let k = 0.62 + 0.48 * dot.max(0.0);
    let (side, base) = match t.paint {
        Paint::Face(i) => (Some(i), c.face),
        Paint::Laminate => (None, [c.laminate; 16]),
        Paint::Metal => (None, [c.metal; 16]),
        Paint::Body => (None, [c.body; 16]),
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
    })
}

/// Draws one triangle into a band that starts at row `y0`.
fn fill(t: &Flat, masks: &[Mask; 2], y0: usize, w: usize, color: &mut [Color32], z: &mut [f32]) {
    let rows = z.len() / w;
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
        for (i, (px, z)) in color[span.clone()].iter_mut().zip(&mut z[span]).enumerate() {
            let i = i as f32;
            let d = from[0] + g[0].1 * i;
            if d <= *z {
                continue;
            }
            let flags = match t.side {
                None => 0,
                Some(s) => {
                    let m = &masks[s];
                    let u = ((from[1] + g[1].1 * i) as usize).min(m.width - 1);
                    let v = ((from[2] + g[2].1 * i) as usize).min(m.height - 1);
                    let f = m.data[v * m.width + u];
                    if f & BOARD == 0 {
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

/// `ss` samples per pixel in each direction. The background stays transparent.
pub fn render(
    tris: &[Tri],
    masks: &[Mask; 2],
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
        .iter()
        .filter_map(|t| flatten(t, cam, colors, size, ss as f32))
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
                let mut color = Vec::new();
                let mut depth = Vec::new();
                for (y0, band) in job {
                    let len = band.len() * ss * ss;
                    color.clear();
                    color.resize(len, Color32::TRANSPARENT);
                    depth.clear();
                    depth.resize(len, f32::MIN);
                    for t in flat {
                        fill(t, masks, y0, wide, &mut color, &mut depth);
                    }
                    for (i, px) in band.iter_mut().enumerate() {
                        let first = i / w * ss * wide + i % w * ss;
                        let mut sum = [0_usize; 4];
                        for y in 0..ss {
                            for c in &color[first + y * wide..][..ss] {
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
