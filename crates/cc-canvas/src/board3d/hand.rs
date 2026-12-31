//! What is under the pointer, and what the bodies say about the board: heights, collisions, overhang.
use super::raster::Camera;
use super::scene::{Bodies, Item, Scene};
use cc_model::FootprintId;

type P = [f32; 3];

fn minus(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: P, b: P) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P, b: P) -> P {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn length(a: P) -> f32 {
    dot(a, a).sqrt()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub at: P,
    /// Nothing: the board itself.
    pub part: Option<FootprintId>,
    /// The nearest corner of the body there.
    pub corner: Option<P>,
}
/// The nearest thing at a point of the view plane.
pub fn pick(
    scene: &Scene,
    bodies: &Bodies,
    shown: impl Fn(FootprintId) -> bool,
    cam: &Camera,
    at: [f32; 2],
) -> Option<Hit> {
    let toward = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|a| cam.turn(a)[2]);
    let side = |a: P, b: P| (b[0] - a[0]) * (at[1] - a[1]) - (b[1] - a[1]) * (at[0] - a[0]);
    let mut best: Option<(f32, Hit)> = None;
    for i in bodies.items.iter().filter(|i| shown(i.id)) {
        let around = corners(i.lo, i.hi).map(|p| cam.turn(p));
        if (0..2)
            .any(|k| around.iter().all(|p| p[k] < at[k]) || around.iter().all(|p| p[k] > at[k]))
        {
            continue;
        }
        for t in bodies.triangles(i) {
            let [a, b, c] = t.map(|p| cam.turn(p));
            let w = [side(b, c), side(c, a), side(a, b)];
            let sum = w[0] + w[1] + w[2];
            let inside = w.iter().all(|v| *v >= 0.0) || w.iter().all(|v| *v <= 0.0);
            if !inside || sum == 0.0 {
                continue;
            }
            let z = (w[0] * a[2] + w[1] * b[2] + w[2] * c[2]) / sum;
            if best.is_none_or(|b| z > b.0) {
                let p = [0, 1, 2].map(|k| (w[0] * t[0][k] + w[1] * t[1][k] + w[2] * t[2][k]) / sum);
                let near = |x: &P, y: &P| length(minus(*x, p)).total_cmp(&length(minus(*y, p)));
                let hit = Hit {
                    at: p,
                    part: Some(i.id),
                    corner: t.into_iter().min_by(near),
                };
                best = Some((z, hit));
            }
        }
    }
    // The ray against the face of the board that is in view.
    let z = scene.size[2] / 2.0 * toward[2].signum();
    if toward[2].abs() > 1e-3 {
        let depth = (z - back(cam, [at[0], at[1], 0.0])[2]) / toward[2];
        let p = back(cam, [at[0], at[1], depth]);
        if best.is_none_or(|b| depth > b.0) && scene.inside([p[0], p[1]]) {
            let hit = Hit {
                at: p,
                part: None,
                corner: None,
            };
            best = Some((depth, hit));
        }
    }
    best.map(|b| b.1)
}
/// The opposite of `Camera::turn`.
pub fn back(cam: &Camera, v: P) -> P {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|axis| dot(cam.turn(axis), v))
}
pub fn corners(lo: P, hi: P) -> [P; 8] {
    let pick = |i: usize, k: usize| if i >> k & 1 == 0 { lo[k] } else { hi[k] };
    [0, 1, 2, 3, 4, 5, 6, 7].map(|i| [0, 1, 2].map(|k| pick(i, k)))
}

/// What the bodies say about the board, in mm.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// The height of each part above its side of the board: front, then back; highest first.
    pub heights: [Vec<(FootprintId, f32)>; 2],
    /// Parts whose bodies run into each other.
    pub touching: Vec<(FootprintId, FootprintId)>,
    /// Parts that reach over the edge of the board, and how far.
    pub over: Vec<(FootprintId, f32)>,
}
/// Bodies may enter each other this far, mm: models are not more exact.
const SLACK: f32 = 0.05;

pub fn report(scene: &Scene, bodies: &Bodies) -> Report {
    let half = scene.size.map(|v| v / 2.0);
    let mut out = Report::default();
    for i in &bodies.items {
        // A lead that comes out on the other side counts there too.
        for (side, high) in [(0, i.hi[2] - half[2]), (1, -i.lo[2] - half[2])] {
            if high > 0.0 {
                out.heights[side].push((i.id, high));
            }
        }
        // shortcut: measured from the box around the board, use the outline when boards with notches need it
        let reach = |points: &mut dyn Iterator<Item = P>| {
            let far = |p: P| (p[0].abs() - half[0]).max(p[1].abs() - half[1]);
            points.map(far).fold(0.0, f32::max)
        };
        if reach(&mut corners(i.lo, i.hi).into_iter()) > SLACK {
            let far = reach(&mut bodies.triangles(i).flatten());
            if far > SLACK {
                out.over.push((i.id, far));
            }
        }
    }
    for list in out.heights.iter_mut().chain([&mut out.over]) {
        list.sort_by(|a, b| b.1.total_cmp(&a.1));
    }
    let mut order: Vec<&Item> = bodies.items.iter().collect();
    order.sort_by(|a, b| a.lo[0].total_cmp(&b.lo[0]));
    for (n, a) in order.iter().enumerate() {
        for b in order[n + 1..]
            .iter()
            .take_while(|b| b.lo[0] < a.hi[0] - SLACK)
        {
            let lo = [0, 1, 2].map(|k| a.lo[k].max(b.lo[k]) + SLACK / 2.0);
            let hi = [0, 1, 2].map(|k| a.hi[k].min(b.hi[k]) - SLACK / 2.0);
            if (0..3).all(|k| lo[k] < hi[k]) && meet(bodies, a, b, lo, hi) {
                out.touching.push((a.id.min(b.id), a.id.max(b.id)));
            }
        }
    }
    out.touching.sort();
    out
}
/// Does a surface of one part cut one of the other inside the box, or is one inside the other?
fn meet(bodies: &Bodies, a: &Item, b: &Item, lo: P, hi: P) -> bool {
    // `axes`: 3 for the box, 2 also for what is above and below it.
    let near = |i: &Item, axes: usize| -> Vec<[P; 3]> {
        let all = bodies.triangles(i);
        all.filter(|t| {
            (0..axes).all(|k| t.iter().any(|p| p[k] > lo[k]) && t.iter().any(|p| p[k] < hi[k]))
        })
        .collect()
    };
    let up = if a.hi[2] + a.lo[2] > 0.0 { 1.0 } else { -1.0 };
    let (tall, other) = (near(a, 2), near(b, 2));
    if within(&tall, &other, up, lo, hi) || within(&other, &tall, up, lo, hi) {
        return true;
    }
    let (a, b) = (near(a, 3), near(b, 3));
    a.iter().any(|s| {
        let apart = |t: &[P; 3]| {
            (0..3).any(|k| {
                s.iter().all(|p| t.iter().all(|q| p[k] < q[k]))
                    || s.iter().all(|p| t.iter().all(|q| p[k] > q[k]))
            })
        };
        b.iter()
            .filter(|t| !apart(t))
            .any(|t| cuts(s, t, lo, hi) || cuts(t, s, lo, hi))
    })
}
/// Are most points of `a` in the box under an odd number of surfaces of `b`? Simple shapes are open towards the
/// board, so only the way up counts.
fn within(a: &[[P; 3]], b: &[[P; 3]], up: f32, lo: P, hi: P) -> bool {
    let middle = |t: &[P; 3]| [0, 1, 2].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0);
    let inside = |p: &P| (0..3).all(|k| (lo[k]..hi[k]).contains(&p[k]));
    let points: Vec<P> = a.iter().map(middle).filter(inside).take(9).collect();
    let under = |p: &&P| {
        let above = |t: &&[P; 3]| {
            let side = |i: usize| {
                let (c, d) = (t[i], t[(i + 1) % 3]);
                (d[0] - c[0]) * (p[1] - c[1]) - (d[1] - c[1]) * (p[0] - c[0])
            };
            let w = [side(1), side(2), side(0)];
            let sum = w[0] + w[1] + w[2];
            let hit = w.iter().all(|v| *v > 0.0) || w.iter().all(|v| *v < 0.0);
            let z = (w[0] * t[0][2] + w[1] * t[1][2] + w[2] * t[2][2]) / sum;
            hit && (z - p[2]) * up > 0.0
        };
        b.iter().filter(above).count() % 2 == 1
    };
    points.iter().filter(under).count() * 2 > points.len()
}
/// Does an edge of `s` go through `t`, inside the box?
fn cuts(s: &[P; 3], t: &[P; 3], lo: P, hi: P) -> bool {
    let n = cross(minus(t[1], t[0]), minus(t[2], t[0]));
    (0..3).any(|i| {
        let (p, q) = (s[i], s[(i + 1) % 3]);
        let (d, e) = (dot(minus(p, t[0]), n), dot(minus(q, t[0]), n));
        if (d > 0.0) == (e > 0.0) || d == e {
            return false;
        }
        let k = d / (d - e);
        let at = [0, 1, 2].map(|j| p[j] + (q[j] - p[j]) * k);
        (0..3).all(|j| (lo[j]..hi[j]).contains(&at[j]))
            && (0..3).all(|j| {
                let edge = minus(t[(j + 1) % 3], t[j]);
                dot(cross(edge, minus(at, t[j])), n) >= 0.0
            })
    })
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use cc_model::*;

    /// One frame of 400 x 300 points.
    fn frame(ctx: &egui::Context, p: &Arc<Project>, s: &mut State, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| show(ui, p, s));
        out.textures_delta.clear();
    }
    fn press(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }
    fn click(ctx: &egui::Context, p: &Arc<Project>, s: &mut State, at: Pos2) {
        frame(ctx, p, s, vec![egui::Event::PointerMoved(at)]);
        frame(ctx, p, s, vec![press(at, true)]);
        frame(ctx, p, s, vec![press(at, false)]);
    }
    /// Where a point of the scene is on the screen now.
    fn on_screen(s: &State, at: [f32; 3]) -> Pos2 {
        let r = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
        let scene = &s.cache.scene.as_ref().unwrap().2;
        screen(&camera(s, scene, r), r, at)
    }
    fn top(s: &State, n: usize) -> (FootprintId, [f32; 3], [f32; 3]) {
        let i = &s.cache.bodies.as_ref().unwrap().2.items[n];
        (i.id, i.lo, i.hi)
    }
    fn start() -> (egui::Context, Arc<Project>, State) {
        let (ctx, p) = (egui::Context::default(), Arc::new(samples::divider()));
        let mut s = State::default();
        frame(&ctx, &p, &mut s, vec![]);
        (ctx, p, s)
    }
    #[test]
    fn a_click_picks_the_part_and_a_hidden_one_is_not_in_the_way() {
        let (ctx, p, mut s) = start();
        let (id, lo, hi) = top(&s, 1);
        let at = on_screen(&s, [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, hi[2]]);
        click(&ctx, &p, &mut s, at);
        assert_eq!(s.clicked.take(), Some(Some(id)));
        s.hidden.insert(id);
        click(&ctx, &p, &mut s, at);
        assert_eq!(s.clicked.take(), Some(None));
        s.hidden.clear();
        // Fit to it: it is in the middle and large.
        (s.selected, s.fit_selected) = (vec![id], true);
        let zoom = s.zoom;
        frame(&ctx, &p, &mut s, vec![]);
        let mid = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        assert!(on_screen(&s, mid).distance(Pos2::new(200.0, 150.0)) < 1.0);
        assert!(s.zoom > 3.0 * zoom);
    }
    #[test]
    fn the_view_turns_around_the_point_under_the_pointer() {
        let (ctx, p, mut s) = start();
        let half = s.size[2] / 2.0;
        let grip = [12.0, 9.0, half];
        let at = on_screen(&s, grip);
        frame(&ctx, &p, &mut s, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &p, &mut s, vec![press(at, true)]);
        let yaw = s.yaw;
        for i in 1..5 {
            let to = at + vec2(10.0 * i as f32, 4.0 * i as f32);
            frame(&ctx, &p, &mut s, vec![egui::Event::PointerMoved(to)]);
        }
        assert!((s.yaw - yaw).abs() > 0.2);
        let now = on_screen(&s, grip);
        assert!(now.distance(at) < 0.5, "{at:?} {now:?}");
    }
    #[test]
    fn the_ends_of_the_axes_are_views() {
        let r = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
        for (i, (axis, _, [yaw, pitch])) in ENDS.into_iter().enumerate() {
            let cam = Camera {
                yaw,
                pitch,
                scale: 1.0,
                pan: [0.0; 2],
            };
            // It points at the viewer, and z is up in the views from the side.
            assert!(cam.turn(axis)[2] > 0.999, "{axis:?}");
            assert!(i % 3 == 2 || cam.turn([0.0, 0.0, 1.0])[1] > 0.999);
        }
        let (ctx, p, mut s) = start();
        let all = ends(r, &camera(&s, &s.cache.scene.as_ref().unwrap().2, r));
        let x = all.iter().find(|e| e.1 == 0).unwrap().2.to_pos2();
        click(&ctx, &p, &mut s, x);
        assert_eq!([s.yaw, s.pitch], ENDS[0].2);
        assert_eq!(s.clicked, None);
    }
    #[test]
    fn two_clicks_measure() {
        let (ctx, p, mut s) = start();
        s.measure = true;
        let half = s.size[2] / 2.0;
        for (n, x) in [(1, -15.0), (2, -5.0), (1, 0.0)] {
            let at = on_screen(&s, [x, -13.0, half]);
            click(&ctx, &p, &mut s, at);
            assert_eq!(s.points.len(), n);
            if let [a, b] = s.points[..] {
                assert!((hand::length(hand::minus(a, b)) - 10.0).abs() < 0.05);
            }
        }
        assert_eq!(s.clicked, None);
    }
    #[test]
    fn heights_collisions_and_overhang_are_reported() {
        let (ctx, mut p, mut s) = start();
        assert!(s.report.touching.is_empty() && s.report.over.is_empty());
        let (highest, h) = s.report.heights[0][0];
        let i = (0..4).map(|n| top(&s, n)).find(|i| i.0 == highest).unwrap();
        assert!((i.2[2] - s.size[2] / 2.0 - h).abs() < 1e-4);
        let b = Arc::make_mut(&mut p).board.as_mut().unwrap();
        let ids: Vec<FootprintId> = b.footprints.keys().copied().collect();
        // One part into another, a third over the left edge.
        let at = b.footprints[&ids[0]].at;
        b.footprints.get_mut(&ids[1]).unwrap().at = at + Pt::mm(0.3, 0.2);
        b.footprints.get_mut(&ids[2]).unwrap().at = Pt::mm(0.0, 15.0);
        frame(&ctx, &p, &mut s, vec![]);
        assert_eq!(s.report.touching, [(ids[0], ids[1])]);
        assert_eq!(s.report.over.len(), 1);
        assert!(s.report.over[0].0 == ids[2] && s.report.over[0].1 > 0.3);
    }
}
