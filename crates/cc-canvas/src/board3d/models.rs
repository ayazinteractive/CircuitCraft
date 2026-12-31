//! Real bodies of parts: STEP files read on worker threads, their triangles kept for the whole process.
use super::raster::Part;
use super::scene::Scene;
use cc_geom::place;
use cc_model::{Model3d, Placed, Pt};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

/// Finds the file of a model path.
pub type Locate = fn(&str) -> Option<PathBuf>;
/// Chord tolerances in mm: for a whole board on the screen, and for a close look.
pub const COARSE: f64 = 0.08;
pub const FINE: f64 = 0.02;
/// Threads that read files at the same time.
const WORKERS: usize = 4;

pub struct Body {
    pub tris: Vec<cc_step::Triangle>,
    /// Lowest and highest corner.
    bounds: [[f32; 3]; 2],
}
impl Body {
    /// The corners of the box around the body.
    pub fn corners(&self) -> [[f32; 3]; 8] {
        [0, 1, 2, 3, 4, 5, 6, 7].map(|i| [0, 1, 2].map(|k| self.bounds[i >> k & 1][k]))
    }
}
#[derive(Clone)]
enum Slot {
    Waiting,
    Ready(Arc<Body>),
    /// Not installed, or not readable.
    Missing,
}
type Key = (String, u64);
#[derive(Default)]
struct Store {
    slots: HashMap<Key, Slot>,
    queue: VecDeque<(Key, Locate)>,
    workers: usize,
    /// Changes with every body that arrives.
    version: u64,
}
static STORE: Mutex<Option<Store>> = Mutex::new(None);
fn with<T>(f: impl FnOnce(&mut Store) -> T) -> T {
    let mut store: MutexGuard<Option<Store>> = STORE.lock().unwrap_or_else(|e| e.into_inner());
    f(store.get_or_insert_default())
}
pub fn version() -> u64 {
    with(|s| s.version)
}

fn read(path: &str, locate: Locate, tolerance: f64) -> Option<Body> {
    let tris = cc_step::read(&locate(path)?, tolerance).ok()?;
    let mut bounds = [[f32::MAX; 3], [f32::MIN; 3]];
    for p in tris.iter().flat_map(|t| t.at) {
        for (k, v) in p.into_iter().enumerate() {
            bounds[0][k] = bounds[0][k].min(v);
            bounds[1][k] = bounds[1][k].max(v);
        }
    }
    let sane = bounds.iter().flatten().all(|v| v.is_finite());
    sane.then_some(Body { tris, bounds })
}
/// Reads what the board needs and is not known yet. `done` is called after every file.
pub fn request<'a>(
    paths: impl Iterator<Item = &'a str>,
    locate: Locate,
    tolerance: f64,
    done: impl Fn() + Clone + Send + 'static,
) {
    with(|s| {
        for path in paths {
            let key = (path.to_owned(), tolerance.to_bits());
            if !s.slots.contains_key(&key) {
                s.slots.insert(key.clone(), Slot::Waiting);
                s.queue.push_back((key, locate));
            }
        }
        while s.workers < WORKERS.min(s.queue.len()) {
            s.workers += 1;
            let done = done.clone();
            std::thread::spawn(move || work(&done));
        }
    });
}
fn work(done: &impl Fn()) {
    // The last look at the queue and signing off happen under one lock, so no request is left behind.
    while let Some((key, locate)) = with(|s| {
        let next = s.queue.pop_front();
        s.workers -= usize::from(next.is_none());
        next
    }) {
        let body = read(&key.0, locate, f64::from_bits(key.1));
        with(|s| {
            let slot = body.map_or(Slot::Missing, |b| Slot::Ready(Arc::new(b)));
            s.slots.insert(key, slot);
            s.version += 1;
        });
        done();
    }
}

/// Adds the real bodies of a footprint. `false` if it still needs its simple one; the note says why.
pub fn parts(
    f: &Placed,
    scene: &Scene,
    tolerance: f64,
    out: &mut Vec<Part>,
) -> (bool, Option<&'static str>) {
    let slot = |m: &Model3d, t: f64| with(|s| s.slots.get(&(m.path.clone(), t.to_bits())).cloned());
    // The other precision stands in until the wanted one is there.
    let other = if tolerance == FINE { COARSE } else { FINE };
    let (before, mut note) = (out.len(), None);
    for m in &f.footprint.models {
        match (slot(m, tolerance), slot(m, other)) {
            (Some(Slot::Ready(body)), _)
            | (Some(Slot::Waiting) | None, Some(Slot::Ready(body))) => {
                let at = position(m, f, scene);
                out.push(Part {
                    at,
                    body,
                    tint: None,
                });
            }
            (Some(Slot::Missing), _) => note = Some(super::MISSING),
            _ => {
                out.truncate(before);
                return (false, Some(super::LOADING));
            }
        }
    }
    (out.len() > before, note)
}

/// Rows of an affine map: three factors and the shift.
pub type Affine = [[f32; 4]; 3];
/// From the model's file to the scene.
fn position(m: &Model3d, f: &Placed, scene: &Scene) -> Affine {
    let (mut col, mut shift) = ([[0.0; 3]; 3], m.offset);
    for (k, c) in col.iter_mut().enumerate() {
        // Scaled first, then turned clockwise around x, y and z.
        let mut v = [0.0; 3];
        v[k] = m.scale[k];
        for (axis, angle) in m.rotate.iter().enumerate() {
            let (s, c) = (-angle).to_radians().sin_cos();
            let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
            (v[a], v[b]) = (v[a] * c - v[b] * s, v[a] * s + v[b] * c);
        }
        *c = v;
    }
    // A metre keeps the rounding to whole nanometres small.
    const FAR: i64 = 1_000_000_000;
    let at = |x, y| {
        let p = place(Pt::new(x, y), f.at, f.rot, f.back);
        scene.at((p.x.0 as f64, p.y.0 as f64))
    };
    let (o, x, y) = (at(0, 0), at(FAR, 0), at(0, -FAR)); // models have y up
    let up = if f.back { -1.0 } else { 1.0 };
    let turn = |v: [f64; 3]| {
        let flat = |k: usize| ((x[k] - o[k]) * v[0] + (y[k] - o[k]) * v[1]) / 1000.0;
        [flat(0), flat(1), up * v[2]]
    };
    let half = f64::from(scene.size[2]) / 2.0;
    shift = turn(shift);
    shift = [shift[0] + o[0], shift[1] + o[1], shift[2] + up * half];
    let col = col.map(turn);
    [0, 1, 2].map(|r| [col[0][r], col[1][r], col[2][r], shift[r]].map(|v| v as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_model::*;

    fn placed(back: bool, model: Model3d) -> Placed {
        Placed {
            symbol: None,
            designator: "R1".into(),
            footprint: Footprint {
                models: vec![model],
                ..Footprint::default()
            },
            at: Pt::mm(5.0, 7.0),
            rot: Angle(90_000),
            back,
            locked: false,
            nets: Default::default(),
            not_fitted: false,
            value: String::new(),
        }
    }
    fn model(path: &str) -> Model3d {
        Model3d {
            path: path.into(),
            offset: [1.0, 2.0, 3.0],
            scale: [1.0, 1.0, 2.0],
            rotate: [90.0, 0.0, 0.0],
        }
    }
    fn board(f: Placed) -> Board {
        let c = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)].map(|(x, y)| Pt::mm(x, y));
        let kind = DrawingKind::Poly(Poly {
            outer: c.to_vec(),
            holes: vec![],
        });
        Board {
            outline: vec![Drawing {
                layer: EDGE,
                width: Nm(0),
                kind,
            }],
            footprints: [(FootprintId(1), f)].into(),
            ..Board::default()
        }
    }
    #[test]
    fn both_sides_turn_the_body_and_never_mirror_it() {
        for back in [false, true] {
            let f = placed(back, model(""));
            let scene = super::super::scene::build(&board(f.clone()), &ViaRules::default(), 64);
            let m = position(&f.footprint.models[0], &f, &scene);
            let map = |p: [f32; 3]| m.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3]);
            let at = |x: f64, y: f64, z: f64| {
                let p = place(Pt::mm(x, -y), f.at, f.rot, f.back);
                let [x, y] = scene.at((p.x.0 as f64, p.y.0 as f64));
                let half = f64::from(scene.size[2]) / 2.0;
                [x, y, (z + half) * if back { -1.0 } else { 1.0 }].map(|v| v as f32)
            };
            // Turned clockwise around x: z goes to y, y goes down. z is scaled before that.
            for (from, to) in [
                ([0.0, 0.0, 0.0], at(1.0, 2.0, 3.0)),
                ([1.0, 0.0, 0.0], at(2.0, 2.0, 3.0)),
                ([0.0, 1.0, 0.0], at(1.0, 2.0, 2.0)),
                ([0.0, 0.0, 1.0], at(1.0, 4.0, 3.0)),
            ] {
                let got = map(from);
                assert!(
                    (0..3).all(|k| (got[k] - to[k]).abs() < 1e-4),
                    "{got:?} {to:?}"
                );
            }
            let [a, b, c] = m;
            let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0]);
            assert!((det - 2.0).abs() < 1e-4);
        }
    }
    #[test]
    fn a_missing_file_is_reported_and_the_simple_body_stays() {
        let path = "no such file for this test";
        let mut f = placed(false, model(path));
        f.footprint.pads = samples::divider().board.unwrap().footprints[&FootprintId(2)]
            .footprint
            .pads
            .clone();
        let b = board(f);
        let scene = super::super::scene::build(&b, &ViaRules::default(), 64);
        let (send, wait) = std::sync::mpsc::channel();
        request(
            [path].into_iter(),
            |_| None,
            COARSE,
            move || send.send(()).unwrap(),
        );
        wait.recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        let bodies = super::super::scene::bodies(&b, &scene, Some(COARSE), &Default::default());
        assert_eq!(bodies.notes, [super::super::MISSING]);
        assert!(bodies.real.is_empty() && !bodies.simple.is_empty());
    }
}
