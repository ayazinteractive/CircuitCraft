use super::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

const KICAD: &str = "/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels";

pub fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            files(&p, out);
        } else if p.extension().is_some_and(|e| e == "step") {
            out.push(p);
        }
    }
}
pub fn bounds(t: &[Triangle]) -> [f32; 3] {
    [0, 1, 2].map(|k| {
        let v = t.iter().flat_map(|t| t.at).map(|p| p[k]);
        v.clone().fold(f32::MIN, f32::max) - v.fold(f32::MAX, f32::min)
    })
}
/// All installed files: `cargo test --release -p cc-step -- --ignored --nocapture`.
/// `STEP_ONLY` picks files whose path contains the text.
#[test]
#[ignore]
fn every_installed_model() {
    let only = std::env::var("STEP_ONLY").unwrap_or_default();
    let mut all = Vec::new();
    files(Path::new(KICAD), &mut all);
    all.retain(|p| p.to_string_lossy().contains(&only));
    all.sort();
    let tolerance = std::env::var("STEP_TOLERANCE").map_or(0.02, |t| t.parse().unwrap());
    let next = AtomicUsize::new(0);
    let rows = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(p) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let start = Instant::now();
                    let r = load(p, tolerance);
                    let ms = start.elapsed().as_secs_f64() * 1e3;
                    rows.lock().unwrap().push((p, r, ms));
                }
            });
        }
    });
    let mut rows = rows.into_inner().unwrap();
    rows.sort_by_key(|r| r.0);
    let mut why: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut note = |k: String, p: &Path| {
        let name = p.strip_prefix(KICAD).unwrap().display().to_string();
        why.entry(k).or_default().push(name);
    };
    let (mut full, mut part, mut fail, mut tight, mut solids, mut positive) = (0, 0, 0, 0, 0, 0);
    let mut tris = Vec::new();
    for (p, r, ms) in &rows {
        if *ms > 2000.0 {
            note("over 2 s".into(), p);
        }
        match r {
            Err(e) => {
                fail += 1;
                note(format!("FAIL {e}"), p);
            }
            Ok(l) => {
                if l.failed.is_empty() {
                    full += 1;
                } else {
                    part += 1;
                    let mut kinds = l.failed.clone();
                    kinds.sort();
                    kinds.dedup();
                    kinds.into_iter().for_each(|k| note(format!("PART {k}"), p));
                }
                tris.push((l.tris.len(), p));
                if l.seams.0 == 0 {
                    tight += 1;
                } else {
                    note("not watertight".into(), p);
                }
                solids += l.volumes.len();
                let good = l.volumes.iter().filter(|v| **v > 0.0).count();
                positive += good;
                if good < l.volumes.len() {
                    note("negative volume".into(), p);
                }
                let b = bounds(&l.tris);
                let ok = |v: &f32| (0.02..250.0).contains(v);
                if !b.iter().all(ok) {
                    note("odd size".into(), p);
                }
            }
        }
    }
    let mut ms: Vec<_> = rows.iter().map(|r| (r.2, r.0)).collect();
    ms.sort_by(|a, b| a.0.total_cmp(&b.0));
    tris.sort();
    for (k, v) in &why {
        println!("{:5} {k}: {}", v.len(), v[..v.len().min(6)].join(" | "));
    }
    let n = rows.len();
    println!(
        "{n} files: {full} full, {part} partial, {fail} failed; {tight} watertight; {positive} of {solids} closed solids positive"
    );
    println!(
        "ms: median {:.1}, 95% {:.1}, worst {:.0} {}",
        ms[n / 2].0,
        ms[n * 95 / 100].0,
        ms[n - 1].0,
        ms[n - 1].1.display()
    );
    let t = tris.len();
    println!(
        "triangles: median {}, 95% {}, most {:?}",
        tris[t / 2].0,
        tris[t * 95 / 100].0,
        tris[t - 1]
    );
}

/// Writes the records of a file; `at` gives the number a record gets.
#[derive(Default)]
struct Pen(String, u32);
impl Pen {
    fn add(&mut self, record: impl std::fmt::Display) -> u32 {
        self.1 += 1;
        self.0 += &format!("#{} = {record};\n", self.1);
        self.1
    }
    fn point(&mut self, p: [f64; 3]) -> u32 {
        self.add(format!(
            "CARTESIAN_POINT('',({:?},{:?},{:?}))",
            p[0], p[1], p[2]
        ))
    }
    fn dir(&mut self, p: [f64; 3]) -> u32 {
        self.add(format!("DIRECTION('',({:?},{:?},{:?}))", p[0], p[1], p[2]))
    }
    fn vertex(&mut self, p: [f64; 3]) -> u32 {
        let p = self.point(p);
        self.add(format!("VERTEX_POINT('',#{p})"))
    }
    fn frame(&mut self, o: [f64; 3], z: [f64; 3], x: [f64; 3]) -> u32 {
        let (o, z, x) = (self.point(o), self.dir(z), self.dir(x));
        self.add(format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"))
    }
    /// `loops`: edges with their direction.
    fn face(&mut self, surface: u32, loops: &[&[(u32, bool)]]) -> u32 {
        let flag = |b: bool| if b { ".T." } else { ".F." };
        let mut bounds = Vec::new();
        for l in loops {
            let edges: Vec<u32> = l
                .iter()
                .map(|(e, d)| self.add(format!("ORIENTED_EDGE('',*,*,#{e},{})", flag(*d))))
                .collect();
            let l = self.add(format!("EDGE_LOOP('',({}))", list(&edges)));
            bounds.push(self.add(format!("FACE_BOUND('',#{l},.T.)")));
        }
        self.add(format!(
            "ADVANCED_FACE('',({}),#{surface},.T.)",
            list(&bounds)
        ))
    }
    fn file(self) -> Vec<u8> {
        format!(
            "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n{}ENDSEC;\nEND-ISO-10303-21;",
            self.0
        )
        .into_bytes()
    }
}
fn list(ids: &[u32]) -> String {
    ids.iter()
        .map(|i| format!("#{i}"))
        .collect::<Vec<_>>()
        .join(",")
}
const Z: [f64; 3] = [0.0, 0.0, 1.0];
const DOWN: [f64; 3] = [0.0, 0.0, -1.0];
const X: [f64; 3] = [1.0, 0.0, 0.0];
/// A cylinder of radius 1 and height 2 with a dome of the same radius, red with a blue wall.
/// `seam`: the wall and the dome have the edge that other programs leave out.
/// It stands in an assembly at x = 10, turned upside down, and is measured in centimetres.
pub fn capsule(seam: bool) -> Vec<u8> {
    let mut p = Pen::default();
    let (low, high) = (p.vertex([1.0, 0.0, 0.0]), p.vertex([1.0, 0.0, 2.0]));
    let circle = |p: &mut Pen, z: f64, v: u32| {
        let f = p.frame([0.0, 0.0, z], Z, X);
        let c = p.add(format!("CIRCLE('',#{f},1.)"));
        p.add(format!("EDGE_CURVE('',#{v},#{v},#{c},.T.)"))
    };
    let (a, b) = (circle(&mut p, 0.0, low), circle(&mut p, 2.0, high));
    let (o, d) = (p.point([1.0, 0.0, 0.0]), p.dir(Z));
    let v = p.add(format!("VECTOR('',#{d},1.)"));
    let l = p.add(format!("LINE('',#{o},#{v})"));
    let up = p.add(format!("EDGE_CURVE('',#{low},#{high},#{l},.T.)"));
    let f = p.frame([0.0; 3], Z, X);
    let wall = p.add(format!("CYLINDRICAL_SURFACE('',#{f},1.)"));
    let wall = if seam {
        p.face(wall, &[&[(a, true), (up, true), (b, false), (up, false)]])
    } else {
        p.face(wall, &[&[(a, true)], &[(b, false)]])
    };
    let f = p.frame([0.0; 3], DOWN, X);
    let floor = p.add(format!("PLANE('',#{f})"));
    let floor = p.face(floor, &[&[(a, false)]]);
    let f = p.frame([0.0, 0.0, 2.0], Z, X);
    let ball = p.add(format!("SPHERICAL_SURFACE('',#{f},1.)"));
    let dome = if seam {
        let top = p.vertex([0.0, 0.0, 3.0]);
        let f = p.frame([0.0, 0.0, 2.0], [0.0, -1.0, 0.0], X);
        let c = p.add(format!("CIRCLE('',#{f},1.)"));
        let e = p.add(format!("EDGE_CURVE('',#{high},#{top},#{c},.T.)"));
        p.face(ball, &[&[(b, true), (e, true), (e, false)]])
    } else {
        p.face(ball, &[&[(b, true)]])
    };
    let shell = p.add(format!("CLOSED_SHELL('',(#{wall},#{floor},#{dome}))"));
    let solid = p.add(format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    for (item, rgb) in [(solid, "1.,0.,0."), (wall, "0.,0.,1.")] {
        let c = p.add(format!("COLOUR_RGB('',{rgb})"));
        let f = p.add(format!("FILL_AREA_STYLE_COLOUR('',#{c})"));
        let f = p.add(format!("FILL_AREA_STYLE('',(#{f}))"));
        let f = p.add(format!("SURFACE_STYLE_FILL_AREA(#{f})"));
        let f = p.add(format!("SURFACE_SIDE_STYLE('',(#{f}))"));
        let f = p.add(format!("SURFACE_STYLE_USAGE(.BOTH.,#{f})"));
        let f = p.add(format!("PRESENTATION_STYLE_ASSIGNMENT((#{f}))"));
        p.add(format!("STYLED_ITEM('',(#{f}),#{item})"));
    }
    let cm = p.add("(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.))");
    let units = p.add(format!(
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{cm})) REPRESENTATION_CONTEXT('',''))"
    ));
    let origin = p.frame([0.0; 3], Z, X);
    let part = p.add(format!(
        "ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{origin},#{solid}),#{units})"
    ));
    let there = p.frame([10.0, 0.0, 0.0], DOWN, X);
    let whole = p.add(format!("SHAPE_REPRESENTATION('',(#{there}),#{units})"));
    let t = p.add(format!(
        "ITEM_DEFINED_TRANSFORMATION('','',#{origin},#{there})"
    ));
    p.add(format!("(REPRESENTATION_RELATIONSHIP('','',#{part},#{whole}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{t}) SHAPE_REPRESENTATION_RELATIONSHIP())"));
    p.file()
}
#[test]
fn units_places_colors_and_seams() {
    for seam in [true, false] {
        let l = product::load(&capsule(seam), 0.01).unwrap();
        assert!(l.failed.is_empty(), "{:?}", l.failed);
        assert_eq!(l.seams.0, 0, "seam {seam}: not watertight");
        // In cm: 2π for the cylinder and 2π/3 for half of a ball.
        let want = std::f64::consts::TAU * 4.0 / 3.0;
        assert!((l.volumes[0] / want - 1.0).abs() < 0.01, "{:?}", l.volumes);
        let of = |k: usize| l.tris.iter().flat_map(|t| t.at).map(move |p| p[k]);
        let low = |k| of(k).fold(f32::MAX, f32::min);
        let high = |k| of(k).fold(f32::MIN, f32::max);
        for (got, want) in [
            (low(0), 90.0),
            (high(0), 110.0),
            (low(2), -30.0),
            (high(2), 0.0),
        ] {
            assert!((got - want).abs() < 0.02, "{got} {want}");
        }
        for t in &l.tris {
            let side = t.at.iter().all(|p| p[2] > -20.001) && t.at.iter().any(|p| p[2] < -0.001);
            assert_eq!(t.color, if side { [0, 0, 255] } else { [255, 0, 0] });
            // The floor is flat; everywhere else the direction leads away from the axis or the middle of the ball.
            let floor = t.at.iter().all(|p| p[2] > -0.001);
            for (p, n) in t.at.iter().zip(t.normal) {
                let want = match () {
                    () if floor => [0.0, 0.0, 1.0],
                    () if side => [(p[0] - 100.0) / 10.0, p[1] / 10.0, 0.0],
                    () => [(p[0] - 100.0) / 10.0, p[1] / 10.0, (p[2] + 20.0) / 10.0],
                };
                let off = |k: usize| (f32::from(n[k]) / 127.0 - want[k]).abs();
                assert!((0..3).all(|k| off(k) < 0.02), "{p:?} {n:?} {want:?}");
            }
        }
    }
}
#[test]
fn a_finer_tolerance_is_closer() {
    let error = |tol| {
        let l = product::load(&capsule(true), tol).unwrap();
        1.0 - l.volumes[0] / (std::f64::consts::TAU * 4.0 / 3.0)
    };
    let (coarse, fine) = (error(1.0), error(0.01));
    assert!(fine > 0.0 && fine * 10.0 < coarse, "{coarse} {fine}");
}
#[test]
fn damaged_files_are_errors() {
    let good = capsule(true);
    let mut seed = 1_u64;
    let mut random = |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % n
    };
    for _ in 0..500 {
        let mut bad = good.clone();
        for _ in 0..1 + random(4) {
            let i = random(bad.len());
            match random(3) {
                0 => bad[i] = b"0123456789().,#'E-$*;"[random(21)],
                1 => drop(bad.remove(i)),
                _ => bad.truncate(bad.len() - random(50)),
            }
        }
        if let Ok(l) = product::load(&bad, 0.05) {
            assert!(
                l.tris
                    .iter()
                    .flat_map(|t| t.at)
                    .flatten()
                    .all(f32::is_finite)
            );
        }
    }
}
