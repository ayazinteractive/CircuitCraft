//! The application icon: a trace in the shape of a C between two pads, and a wire that leaves it.
use crate::Tokens;
use egui::{Color32, Pos2, Rect, Vec2, pos2};

/// The trace on a 1024 x 1024 grid; its ends carry the pads.
const TRACE: [Pos2; 8] = [
    pos2(700., 372.),
    pos2(606., 278.),
    pos2(418., 278.),
    pos2(278., 418.),
    pos2(278., 606.),
    pos2(418., 746.),
    pos2(606., 746.),
    pos2(700., 652.),
];
const WIRE: [Pos2; 2] = [pos2(500., 512.), pos2(925., 512.)];

/// Distance from `p` to the segment from `a` to `b`.
fn far(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let (d, v) = (b - a, p - a);
    let t = (v.dot(d) / d.length_sq().max(f32::EPSILON)).clamp(0.0, 1.0);
    (v - d * t).length()
}
/// Distance to the edge of a rounded square; negative inside.
fn tile(p: Pos2) -> f32 {
    let (area, radius) = (
        Rect::from_min_max(pos2(100., 100.), pos2(924., 924.)),
        184.0,
    );
    let q = (p - area.center()).abs() - area.size() / 2.0 + Vec2::splat(radius);
    q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) - radius
}
/// The picture as rows of red, green, blue and alpha, `side` pixels wide and high.
pub fn rgba(side: u16) -> Vec<u8> {
    let look = Tokens::dark();
    let step = 1024.0 / f32::from(side);
    // Thin lines vanish in the small sizes.
    let bold = if side <= 32 { 12.0 } else { 0.0 };
    let mut out = Vec::with_capacity(usize::from(side).pow(2) * 4);
    for y in 0..side {
        for x in 0..side {
            let p = pos2(f32::from(x) + 0.5, f32::from(y) + 0.5) * step;
            // How much of the pixel lies inside a shape whose edge is `d` away.
            let cover = |d: f32| (0.5 - d / step).clamp(0.0, 1.0);
            let shade = 1.35 - 0.5 * p.y / 1024.0;
            let mut ink = look.raised.to_normalized_gamma_f32();
            let mut paint = |color: Color32, d: f32| {
                let k = cover(d);
                for (a, b) in ink.iter_mut().zip(color.to_normalized_gamma_f32()) {
                    *a += (b - *a) * k;
                }
            };
            let green = look.success;
            let wire = far(p, WIRE[0], WIRE[1]) - 19.0 - bold;
            paint(green, wire.max(tile(p)));
            paint(green, p.distance(WIRE[0]) - 58.0 - bold);
            let trace = TRACE.iter().zip(&TRACE[1..]).map(|(a, b)| far(p, *a, *b));
            paint(look.accent, trace.fold(f32::MAX, f32::min) - 38.0 - bold);
            for end in [TRACE[0], TRACE[7]] {
                paint(look.accent, p.distance(end) - 78.0 - bold);
                paint(look.raised, p.distance(end) - 32.0 + bold / 2.0);
            }
            let alpha = cover(tile(p));
            for c in &ink[..3] {
                out.push((c * shade.clamp(0.0, 1.12) * 255.0).min(255.0) as u8);
            }
            out.push((alpha * 255.0) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_corners_are_clear_and_the_middle_is_not() {
        for side in [16_u16, 256] {
            let (all, n) = (super::rgba(side), usize::from(side));
            assert_eq!(all.len(), n * n * 4);
            assert_eq!((all[3], all[(n * n / 2 + n / 2) * 4 + 3]), (0, 255));
        }
    }
}
