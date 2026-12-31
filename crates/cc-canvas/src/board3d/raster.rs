//! Triangle rasteriser with a depth buffer. Orthographic, so every value is linear over a triangle.
use super::models::{Affine, Body};
use egui::{Color32, ColorImage};
use std::sync::Arc;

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
    /// The direction of a round surface at the corners; zero on a flat one.
    pub normal: [[f32; 3]; 3],
    pub paint: Paint,
}
/// A body read from a file, at its place in the scene.
#[derive(Clone)]
pub struct Part {
    pub at: Affine,
    pub body: Arc<Body>,
    /// Mixed into its colors: the part is selected.
    pub tint: Option<Color32>,
}
/// The color of a selected part.
pub fn tinted(c: Color32, tint: Option<Color32>) -> Color32 {
    tint.map_or(c, |t| c.lerp_to_gamma(t, 0.5))
}
impl Part {
    /// From the file to the scene.
    pub fn place(&self, p: [f32; 3]) -> [f32; 3] {
        self.at
            .map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3])
    }
    /// The corners of the box around the part, in the scene.
    pub fn corners(&self) -> [[f32; 3]; 8] {
        self.body.corners().map(|p| self.place(p))
    }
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

/// A triangle of a part: corners as x, y, depth.
struct Small {
    v: [[f32; 3]; 3],
    color: Color32,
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
/// Brightness of a face by its normal; `None` if it is degenerate or seen edge-on.
fn light(n: [f32; 3]) -> Option<f32> {
    let len = n.iter().map(|v| v * v).sum::<f32>().sqrt();
    if len <= 0.0 || (n[2] / len).abs() < 1e-4 {
        return None;
    }
    // The light stands above the viewer's left shoulder; the visible side always faces the viewer.
    let dot = (n[0] * -0.35 + n[1] * 0.5 + n[2] * 0.79) / len * n[2].signum();
    Some(0.7 + 0.32 * dot.max(0.0))
}
/// The triangles of one thread, and which of them touch each band.
#[derive(Default)]
struct Share {
    small: Vec<Small>,
    bands: Vec<Vec<u32>>,
}
/// Turns the triangles `from..to`, counted over all parts, into samples. `high`: rows per band.
fn place(
    parts: &[Part],
    (from, to): (usize, usize),
    cam: &Camera,
    size: [usize; 2],
    (high, bands): (usize, usize),
    ss: f32,
) -> Share {
    let mut out = Share {
        small: Vec::new(),
        bands: vec![Vec::new(); bands],
    };
    let scale = cam.scale * ss;
    let mid = size.map(|v| v as f32 * 0.5 * ss);
    let edge = size.map(|v| v as f32 * ss);
    // The first and the last sample centre between two coordinates.
    let samples = |a: f32, b: f32| (a - 0.5).ceil() < (b - 0.5).ceil();
    let mut first = 0;
    for part in parts {
        let tris = &part.body.tris;
        let (a, b) = (from.max(first), to.min(first + tris.len()));
        let start = first;
        first += tris.len();
        if a >= b {
            continue;
        }
        // Model to samples in one map.
        let col = |k: usize| cam.turn([part.at[0][k], part.at[1][k], part.at[2][k]]);
        let (x, y, z, o) = (col(0), col(1), col(2), col(3));
        let row = |k: usize, f: f32, s: f32| [x[k] * f, y[k] * f, z[k] * f, o[k] * f + s];
        let m = [
            row(0, scale, mid[0] - cam.pan[0] * scale),
            row(1, -scale, mid[1] + cam.pan[1] * scale),
            row(2, 1.0, 0.0),
        ];
        let map = |p: [f32; 3]| m.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3]);
        let around = part.body.corners().map(map);
        if (0..2)
            .any(|k| around.iter().all(|p| p[k] < 0.0) || around.iter().all(|p| p[k] > edge[k]))
        {
            continue;
        }
        for t in &tris[a - start..b - start] {
            let v = t.at.map(map);
            let low = |k: usize| v[0][k].min(v[1][k]).min(v[2][k]);
            let peak = |k: usize| v[0][k].max(v[1][k]).max(v[2][k]);
            let (x0, x1, y0, y1) = (low(0), peak(0), low(1), peak(1));
            // Most triangles of a small part lie between the samples.
            if x1 < 0.0
                || y1 < 0.0
                || x0 > edge[0]
                || y0 > edge[1]
                || !samples(x0, x1)
                || !samples(y0, y1)
            {
                continue;
            }
            let d = |i: usize, k: usize| v[i][k] - v[0][k];
            // In millimetres again, with y up.
            let n = [
                (d(1, 1) * d(2, 2) - d(1, 2) * d(2, 1)) * -scale,
                (d(1, 2) * d(2, 0) - d(1, 0) * d(2, 2)) * scale,
                -(d(1, 0) * d(2, 1) - d(1, 1) * d(2, 0)),
            ];
            let Some(k) = light(n) else { continue };
            let [red, green, blue] = t.color;
            let id = out.small.len() as u32;
            out.small.push(Small {
                v,
                color: shade(tinted(Color32::from_rgb(red, green, blue), part.tint), k),
            });
            let band = |y: f32| (y.max(0.0) as usize / high).min(bands - 1);
            for b in &mut out.bands[band(y0)..=band(y1)] {
                b.push(id);
            }
        }
    }
    out
}
fn flatten(t: &Tri, cam: &Camera, c: &Colors, size: [usize; 2], ss: f32) -> Option<Flat> {
    let p = t.at.map(|p| cam.turn(p));
    let d = |i: usize, k: usize| p[i][k] - p[0][k];
    let n = [
        d(1, 1) * d(2, 2) - d(1, 2) * d(2, 1),
        d(1, 2) * d(2, 0) - d(1, 0) * d(2, 2),
        d(1, 0) * d(2, 1) - d(1, 1) * d(2, 0),
    ];
    let k = light(n)?;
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

/// As `fill`, for one plain color.
fn fill_small(t: &Small, y0: usize, w: usize, to: &mut Buffers) {
    let rows = to.depth.len() / w;
    let [a, b, c] = t.v;
    let det = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
    let dx = ((b[2] - a[2]) * (c[1] - a[1]) - (c[2] - a[2]) * (b[1] - a[1])) / det;
    let dy = ((c[2] - a[2]) * (b[0] - a[0]) - (b[2] - a[2]) * (c[0] - a[0])) / det;
    if !dx.is_finite() || !dy.is_finite() {
        return;
    }
    // Extrapolation on a sliver must not reach past its corners.
    let (near, far) = (a[2].max(b[2]).max(c[2]), a[2].min(b[2]).min(c[2]));
    let row = |y: f32| ((y - y0 as f32 - 0.5).ceil().max(0.0) as usize).min(rows);
    let (top, bottom) = (a[1].min(b[1]).min(c[1]), a[1].max(b[1]).max(c[1]));
    for r in row(top)..row(bottom) {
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
        let from = a[2] + dx * (l as f32 + 0.5 - a[0]) + dy * (y - a[1]);
        let span = r * w + l..r * w + h;
        let line = to.color[span.clone()].iter_mut().zip(&mut to.depth[span]);
        for (n, (px, z)) in line.enumerate() {
            let d = (from + dx * n as f32).clamp(far, near);
            if d > *z {
                (*px, *z) = (t.color, d);
            }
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
    parts: &[Part],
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
    let all: usize = parts.iter().map(|p| p.body.tris.len()).sum();
    let bands = size[1].div_ceil(BAND);
    let shares: Vec<Share> = std::thread::scope(|s| {
        let share = |i: usize| (all * i / threads, all * (i + 1) / threads);
        let start =
            |i| s.spawn(move || place(parts, share(i), cam, size, (BAND * ss, bands), ss as f32));
        let running: Vec<_> = (0..threads).filter(|_| all > 0).map(start).collect();
        running.into_iter().filter_map(|t| t.join().ok()).collect()
    });
    std::thread::scope(|s| {
        for job in jobs.into_iter().filter(|j| !j.is_empty()) {
            let (flat, shares) = (&flat, &shares);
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
                    for s in shares {
                        for i in &s.bands[y0 / (BAND * ss)] {
                            fill_small(&s.small[*i as usize], y0, wide, &mut to);
                        }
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
