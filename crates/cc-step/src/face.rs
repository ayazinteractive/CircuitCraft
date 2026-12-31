//! One solid: its edges become chords once, and every face is filled between them.
use crate::curve::{Curve, point};
use crate::mesh::{Mesh, area, inside};
use crate::part21::File;
use crate::surface::{Surface, Uv};
use crate::vec::*;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Triangles of one solid.
pub const TRIANGLES: usize = 3_000_000;

pub const CROSSED: &str = "a face border crosses itself";

/// Corners of one face; the work grows with their square.
const CORNERS: usize = 20_000;
/// Time for one file.
const LIMIT: Duration = Duration::from_secs(20);

/// A face border in the parameter plane, unrolled; every corner knows its point.
type Trace = Vec<(Uv, u32)>;

fn span(t: &Trace, k: usize) -> (f64, f64) {
    let v = t.iter().map(|p| p.0[k]);
    (
        v.clone().fold(f64::MAX, f64::min),
        v.fold(f64::MIN, f64::max),
    )
}
/// True if a hole lies across the end of a surface that is unrolled over a whole period.
fn crosses(hole: &Trace, outer: &Trace, period: [Option<f64>; 2]) -> bool {
    (0..2).any(|k| {
        let Some(p) = period[k] else { return false };
        let ((lo, hi), (from, to)) = (span(outer, k), span(hole, k));
        let begin = lo + (from - lo).rem_euclid(p);
        begin + (to - from) > hi + 1e-9
    })
}
/// Splits the border of a surface that is unrolled between two sides of a seam into its two ends.
fn unseam(t: &Trace) -> Option<[(Trace, [f64; 2]); 2]> {
    let n = t.len();
    let edges: HashSet<(u32, u32)> = (0..n).map(|i| (t[i].1, t[(i + 1) % n].1)).collect();
    let seam = |i: usize| edges.contains(&(t[(i + 1) % n].1, t[i % n].1));
    let first = (0..n).find(|&i| seam(i + n - 1) && !seam(i))?;
    let mut out: Vec<(Trace, [f64; 2])> = Vec::new();
    let mut run: Trace = Vec::new();
    for i in first..first + n {
        if !seam(i) {
            run.push(t[i % n]);
        } else if let Some(start) = run.first().copied() {
            let (end, id) = t[i % n];
            if id != start.1 {
                return None;
            }
            out.push((
                std::mem::take(&mut run),
                [end[0] - start.0[0], end[1] - start.0[1]],
            ));
        }
    }
    <[_; 2]>::try_from(out).ok()
}
/// Turns a border that goes around the surface so that it starts where a cut across meets no hole.
fn start_clear(t: Trace, turns: [f64; 2], holes: &[Trace], period: [Option<f64>; 2]) -> Trace {
    let k = usize::from(turns[0] == 0.0);
    let (Some(p), false) = (period[k], holes.is_empty()) else {
        return t;
    };
    let clear = |v: f64| {
        let gap = |h: &Trace| {
            let (lo, hi) = span(h, k);
            let past = (v - lo).rem_euclid(p) - (hi - lo);
            past.min(p - (hi - lo) - past)
        };
        holes.iter().map(gap).fold(f64::MAX, f64::min)
    };
    let better = |a: &usize, b: &usize| clear(t[*a].0[k]).total_cmp(&clear(t[*b].0[k]));
    let i = (0..t.len()).max_by(better).unwrap_or(0);
    let behind = t[..i]
        .iter()
        .map(|(uv, id)| ([uv[0] + turns[0], uv[1] + turns[1]], *id));
    t[i..].iter().copied().chain(behind).collect()
}

pub struct Solid<'a> {
    file: &'a File<'a>,
    tol: f64,
    angle: f64,
    start: Instant,
    vertices: HashMap<u32, u32>,
    /// Points of an edge from its start to its end.
    edges: HashMap<u32, Vec<u32>>,
    pub points: Vec<V>,
    /// Corners and the face they come from.
    pub tris: Vec<([u32; 3], u32)>,
    /// The direction of the surface at every corner of `tris`, up to its sign; zero where it has none.
    pub normals: Vec<[[f32; 3]; 3]>,
    /// Faces that are missing, with the reason.
    pub failed: Vec<String>,
}
impl<'a> Solid<'a> {
    /// `angle`: radians per angle unit of the file. `start`: when the work on the file began.
    pub fn new(file: &'a File<'a>, tol: f64, angle: f64, start: Instant) -> Solid<'a> {
        Solid {
            file,
            tol,
            angle,
            start,
            vertices: HashMap::new(),
            edges: HashMap::new(),
            points: Vec::new(),
            tris: Vec::new(),
            normals: Vec::new(),
            failed: Vec::new(),
        }
    }
    fn add(&mut self, p: V) -> u32 {
        self.points.push(p);
        self.points.len() as u32 - 1
    }
    /// The other side of all triangles from `first` on becomes the outside.
    fn turn_over(&mut self, first: usize) {
        self.tris[first..].iter_mut().for_each(|t| t.0.swap(1, 2));
        self.normals[first..].iter_mut().for_each(|n| n.swap(1, 2));
    }
    pub fn shell(&mut self, id: u32, forward: bool, depth: usize) -> Result<(), String> {
        let e = self.file.get(id)?;
        let p = e.first();
        if p.name.starts_with("ORIENTED_") && depth < 4 {
            return self.shell(p.id(2)?, forward == p.flag(3), depth + 1);
        }
        if !["CLOSED_SHELL", "OPEN_SHELL", "CONNECTED_FACE_SET"].contains(&p.name) {
            return Err(format!("unsupported shell {}", p.name));
        }
        for face in p.ids(1) {
            let first = self.tris.len();
            if let Err(e) = self.face(face, 0) {
                self.failed.push(e);
            }
            if !forward {
                self.turn_over(first);
            }
            if self.tris.len() > TRIANGLES || self.start.elapsed() > LIMIT {
                return Err("the file is too complex".into());
            }
        }
        Ok(())
    }
    fn vertex(&mut self, id: u32) -> Result<u32, String> {
        if let Some(v) = self.vertices.get(&id) {
            return Ok(*v);
        }
        let e = self.file.get(id)?;
        let at = point(self.file, e.first().id(1)?)?;
        let v = self.add(at);
        self.vertices.insert(id, v);
        Ok(v)
    }
    fn edge(&mut self, id: u32) -> Result<Vec<u32>, String> {
        if let Some(e) = self.edges.get(&id) {
            return Ok(e.clone());
        }
        let e = self.file.get(id)?;
        let p = e
            .part("EDGE_CURVE")
            .ok_or_else(|| format!("unsupported edge {}", e.name()))?;
        let (from, to) = (self.vertex(p.id(1)?)?, self.vertex(p.id(2)?)?);
        let curve = Curve::read(self.file, p.id(3)?)?;
        let (a, b) = (self.points[from as usize], self.points[to as usize]);
        let inner = curve.chords(a, b, p.flag(4), from == to, self.tol);
        let mut all = vec![from];
        for q in inner {
            all.push(self.add(q));
        }
        all.push(to);
        self.edges.insert(id, all.clone());
        Ok(all)
    }
    /// The points around a bound, each once. `None`: a single vertex.
    fn bound(&mut self, id: u32, forward: bool) -> Result<Option<Vec<u32>>, String> {
        let e = self.file.get(id)?;
        let p = e.first();
        let mut out: Vec<u32> = Vec::new();
        match p.name {
            "EDGE_LOOP" => {
                for id in p.ids(1) {
                    let e = self.file.get(id)?;
                    let o = e
                        .part("ORIENTED_EDGE")
                        .ok_or_else(|| format!("unsupported edge {}", e.name()))?;
                    let mut points = self.edge(o.id(3)?)?;
                    if !o.flag(4) {
                        points.reverse();
                    }
                    // Where an edge is missing in the file a straight line closes the loop.
                    if out.last() == points.first() {
                        out.pop();
                    }
                    out.extend(points);
                }
                if out.len() > 1 && out.last() == out.first() {
                    out.pop();
                }
            }
            "POLY_LOOP" => {
                for id in p.ids(1) {
                    // Points take the place of vertices.
                    let v = match self.vertices.get(&id) {
                        Some(v) => *v,
                        None => {
                            let at = point(self.file, id)?;
                            let v = self.add(at);
                            self.vertices.insert(id, v);
                            v
                        }
                    };
                    out.push(v);
                }
            }
            "VERTEX_LOOP" => return Ok(None),
            n => return Err(format!("unsupported loop {n}")),
        }
        if !forward {
            out.reverse();
        }
        Ok(Some(out))
    }
    fn face(&mut self, id: u32, depth: usize) -> Result<(), String> {
        let e = self.file.get(id)?;
        let p = e.first();
        if p.name == "ORIENTED_FACE" && depth < 4 {
            let first = self.tris.len();
            self.face(p.id(2)?, depth + 1)?;
            if !p.flag(3) {
                self.turn_over(first);
            }
            return Ok(());
        }
        if !["ADVANCED_FACE", "FACE_SURFACE"].contains(&p.name) {
            return Err(format!("unsupported face {}", p.name));
        }
        let mut loops = Vec::new();
        for b in p.ids(1) {
            let e = self.file.get(b)?;
            let b = e.first();
            loops.extend(self.bound(b.id(1)?, b.flag(2))?);
        }
        let (surface, flip) = Surface::read(self.file, p.id(2)?, self.angle)?;
        let sense = if p.flag(3) != flip { 1.0 } else { -1.0 };
        let rings = self.rings(&surface, loops, sense)?;
        if rings.first().is_none_or(|r| r.len() < 3) {
            return Ok(()); // smaller than the tolerance
        }
        if rings.iter().map(Vec::len).sum::<usize>() > CORNERS {
            return Err("a face with too many corners".into());
        }
        self.fill(&surface, rings, sense > 0.0, id)
    }
    /// The borders in the parameter plane: the outside counter-clockwise, then the holes clockwise.
    fn rings(
        &mut self,
        s: &Surface,
        loops: Vec<Vec<u32>>,
        sense: f64,
    ) -> Result<Vec<Trace>, String> {
        let (mut closed, mut round) = (Vec::new(), Vec::new());
        for ids in loops.iter().filter(|l| !l.is_empty()) {
            let (t, turns) = self.trace(s, ids, sense);
            if turns == [0.0; 2] {
                closed.push(t);
            } else {
                round.push((t, turns));
            }
        }
        if closed.is_empty() && round.is_empty() {
            closed.push(self.whole(s)?);
        }
        let size = |t: &Trace| area(t.iter().map(|p| p.0));
        let period = s.period();
        if round.is_empty() {
            let big =
                |a: &usize, b: &usize| size(&closed[*a]).abs().total_cmp(&size(&closed[*b]).abs());
            let i = (0..closed.len()).max_by(big).unwrap_or(0);
            // A hole across the seam: the seam moves.
            let outer = closed.swap_remove(i);
            match unseam(&outer).filter(|_| closed.iter().any(|h| crosses(h, &outer, period))) {
                Some(two) => round.extend(two),
                None => closed.push(outer),
            }
        }
        let mut outer = match round.len() {
            0 => closed.pop().unwrap_or_default(),
            1 => {
                let (t, turns) = round.remove(0);
                self.cap(s, start_clear(t, turns, &closed, period), turns, sense)?
            }
            2 => {
                let (b, tb) = round.remove(1);
                let (a, ta) = round.remove(0);
                if (0..2).any(|k| (ta[k] + tb[k]).abs() > 1e-6) {
                    return Err("face borders around a surface do not match".into());
                }
                self.belt(s, start_clear(a, ta, &closed, period), b, ta, sense)
            }
            _ => return Err("more than two face borders around a surface".into()),
        };
        if size(&outer) < 0.0 {
            outer.reverse();
        }
        for h in &mut closed {
            if size(h) > 0.0 {
                h.reverse();
            }
            // On a closed surface the hole may have been unrolled one turn away.
            let shifts = |k: usize| match period[k] {
                Some(p) => vec![0.0, p, -p, 2.0 * p, -2.0 * p],
                None => vec![0.0],
            };
            let at = h[0].0;
            let fits = shifts(0)
                .into_iter()
                .flat_map(|u| shifts(1).into_iter().map(move |v| [u, v]))
                .find(|d| inside([at[0] + d[0], at[1] + d[1]], outer.iter().map(|p| p.0)));
            if let Some(d) = fits {
                h.iter_mut()
                    .for_each(|p| p.0 = [p.0[0] + d[0], p.0[1] + d[1]]);
            }
        }
        let mut all = vec![outer];
        all.append(&mut closed);
        Ok(all)
    }
    /// Unrolls a loop, so that neighbouring corners are close in the parameter plane too.
    /// Also returns how far the end is from the start: whole periods if the loop goes around the surface.
    fn trace(&self, s: &Surface, ids: &[u32], sense: f64) -> (Trace, [f64; 2]) {
        let period = s.period();
        let pull = |mut uv: Uv, to: Uv| {
            for k in 0..2 {
                if let Some(p) = period[k] {
                    uv[k] -= ((uv[k] - to[k]) / p).round() * p;
                }
            }
            uv
        };
        let tips: Vec<Option<(usize, f64)>> = ids
            .iter()
            .map(|i| s.tip(self.points[*i as usize]))
            .collect();
        // Start at a corner with known parameters.
        let first = tips.iter().position(Option::is_none).unwrap_or(0);
        let n = ids.len();
        let mut out: Trace = Vec::with_capacity(n + 4);
        // Places in `out` right after a tip.
        let mut jumps: Vec<usize> = Vec::new();
        let mut last: Option<Uv> = None;
        let mut pending: Option<(usize, f64, u32)> = None;
        for k in (0..n).map(|k| (first + k) % n) {
            if let (Some((free, v)), Some(l)) = (tips[k], last) {
                let mut uv = l;
                uv[1 - free] = v;
                out.push((uv, ids[k]));
                pending = Some((free, v, ids[k]));
                continue;
            }
            let mut uv = s.param(self.points[ids[k] as usize], last);
            uv = last.map_or(uv, |l| pull(uv, l));
            if let Some((free, v, id)) = pending.take() {
                let mut again = uv;
                again[1 - free] = v;
                jumps.push(out.len());
                out.push((again, id));
            }
            out.push((uv, ids[k]));
            last = Some(uv);
        }
        let (Some(start), Some(l)) = (out.first().map(|p| p.0), last) else {
            return (out, [0.0; 2]);
        };
        let end = pull(start, l);
        let mut turns = [end[0] - start[0], end[1] - start[1]];
        for (t, p) in turns.iter_mut().zip(period) {
            if p.is_none_or(|p| t.abs() < p / 2.0) {
                *t = 0.0;
            }
        }
        if let Some((free, v, id)) = pending {
            let mut again = end;
            again[1 - free] = v;
            jumps.push(out.len());
            out.push((again, id));
        }
        let Some(&jump) = jumps.first() else {
            return (out, turns);
        };
        let shift = |t: &mut [(Uv, u32)], d: [f64; 2]| {
            t.iter_mut()
                .for_each(|p| p.0 = [p.0[0] + d[0], p.0[1] + d[1]]);
        };
        if turns != [0.0; 2] {
            // A turn is spent at the tip, where it costs nothing.
            shift(&mut out[jump..], turns.map(|t| -t));
        } else if let (Some(&next), Some(p)) = (jumps.get(1), period[0]) {
            // Between two tips the border says nothing about the side; the face's direction does.
            let size = |t: &Trace| area(t.iter().map(|p| p.0)) * sense;
            if size(&out) <= 1e-9 {
                let mut other = out.clone();
                shift(&mut other[jump..next], [p, 0.0]);
                if size(&other) <= 0.0 {
                    shift(&mut other[jump..next], [-2.0 * p, 0.0]);
                }
                out = other;
            }
        }
        (out, [0.0; 2])
    }
    /// Points on a straight line in the parameter plane, without its ends.
    fn line(&mut self, s: &Surface, a: Uv, b: Uv) -> Trace {
        if s.ruled() {
            return Vec::new();
        }
        let at = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        let good = |n: usize| {
            let k = |i: usize| s.at(at(i as f64 / n as f64));
            (0..n).all(|i| {
                let mid = s.at(at((i as f64 + 0.5) / n as f64));
                off_chord(mid, k(i), k(i + 1)) <= self.tol
            })
        };
        let n = (1..10).map(|i| 1 << i).find(|n| good(*n)).unwrap_or(512);
        (1..n)
            .map(|i| {
                let uv = at(i as f64 / n as f64);
                (uv, self.add(s.at(uv)))
            })
            .collect()
    }
    /// A face around a tip that the file does not mention, such as a dome with one circle.
    fn cap(
        &mut self,
        s: &Surface,
        mut t: Trace,
        turns: [f64; 2],
        sense: f64,
    ) -> Result<Trace, String> {
        let none = || String::from("a face border goes around a surface alone");
        if turns[1] != 0.0 {
            return Err(none());
        }
        let (start, id) = t[0];
        let (v, p) = s.end(turns[0] * sense > 0.0, start).ok_or_else(none)?;
        let tip = self.add(p);
        let end = [start[0] + turns[0], start[1]];
        let seam = self.line(s, end, [end[0], v]);
        t.push((end, id));
        t.extend(&seam);
        t.push(([end[0], v], tip));
        t.push(([start[0], v], tip));
        t.extend(
            seam.iter()
                .rev()
                .map(|(uv, i)| ([uv[0] - turns[0], uv[1]], *i)),
        );
        Ok(t)
    }
    /// A face between two borders that both go around the surface.
    fn belt(&mut self, s: &Surface, mut a: Trace, b: Trace, turns: [f64; 2], sense: f64) -> Trace {
        let period = s.period();
        let around = usize::from(turns[0] == 0.0);
        let across = 1 - around;
        let (start, id) = a[0];
        let end = [0, 1].map(|k| start[k] + turns[k]);
        // The corner of `b` that is nearest around the surface.
        let turn = period[around].unwrap_or(1.0);
        let off = |uv: Uv| uv[around] - end[around];
        let far = |uv: Uv| (off(uv) - (off(uv) / turn).round() * turn).abs();
        let i = (0..b.len())
            .min_by(|x, y| far(b[*x].0).total_cmp(&far(b[*y].0)))
            .unwrap_or(0);
        let mut d = [0.0; 2];
        d[around] = -(off(b[i].0) / turn).round() * turn;
        if let Some(p) = period[across] {
            let up = (turns[around] * sense > 0.0) == (around == 0);
            let gap = b[i].0[across] - end[across];
            let want = if up {
                gap.rem_euclid(p)
            } else {
                gap.rem_euclid(p) - p
            };
            d[across] = want - gap;
        }
        let shift = |uv: Uv, back: bool| {
            let k = if back { 1.0 } else { 0.0 };
            [0, 1].map(|j| uv[j] + d[j] - k * turns[j])
        };
        let first = shift(b[i].0, false);
        let seam = self.line(s, end, first);
        a.push((end, id));
        a.extend(&seam);
        a.extend(b[i..].iter().map(|p| (shift(p.0, false), p.1)));
        a.extend(b[..=i].iter().map(|p| (shift(p.0, true), p.1)));
        a.extend(
            seam.iter()
                .rev()
                .map(|(uv, id)| ([0, 1].map(|j| uv[j] - turns[j]), *id)),
        );
        a
    }
    /// The border of a closed surface that has none.
    fn whole(&mut self, s: &Surface) -> Result<Trace, String> {
        let Surface::Sphere { .. } = s else {
            return Err("a face without border".into());
        };
        let (lo, hi) = (-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2);
        let turn = std::f64::consts::TAU;
        let (south, north) = (self.add(s.at([0.0, lo])), self.add(s.at([0.0, hi])));
        let seam = self.line(s, [0.0, lo], [0.0, hi]);
        let mut t = vec![([0.0, lo], south), ([turn, lo], south)];
        t.extend(seam.iter().map(|(uv, i)| ([turn, uv[1]], *i)));
        t.extend([([turn, hi], north), ([0.0, hi], north)]);
        t.extend(seam.iter().rev());
        Ok(t)
    }
    fn fill(
        &mut self,
        s: &Surface,
        rings: Vec<Trace>,
        forward: bool,
        face: u32,
    ) -> Result<(), String> {
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for (uv, _) in &rings[0] {
            for k in 0..2 {
                (lo[k], hi[k]) = (lo[k].min(uv[k]), hi[k].max(uv[k]));
            }
        }
        let on = |(uv, id): &(Uv, u32)| {
            let far = dist(s.at(*uv), self.points[*id as usize]);
            uv.iter().all(|v| v.is_finite()) && (s.flat() || far <= self.tol.max(0.01))
        };
        if !rings.iter().flatten().all(on) {
            return Err("a face border off its surface".into());
        }
        // Lengths on the surface per parameter, so that triangles get a good shape in space.
        let scale = if s.flat() {
            [1.0; 2]
        } else {
            [0, 1].map(|k| {
                let one = |i: i32| {
                    let mut a = [0, 1].map(|j| lo[j] + (hi[j] - lo[j]) * f64::from(i) / 4.0);
                    let mut b = a;
                    let h = ((hi[k] - lo[k]) * 1e-3).max(1e-9);
                    (a[k], b[k]) = (a[k] - h, b[k] + h);
                    dist(s.at(a), s.at(b)) / (2.0 * h)
                };
                (1..4).map(one).fold(1e-6, f64::max)
            })
        };
        let (mut at, mut points, mut ids) = (Vec::<Uv>::new(), Vec::new(), Vec::new());
        let mut lists = Vec::new();
        let mut around = 0.0;
        // One corner per point, except where a seam shows it on both sides.
        let mut known: HashMap<u32, u32> = HashMap::new();
        for r in rings {
            let mut list: Vec<u32> = Vec::with_capacity(r.len());
            for (uv, id) in r {
                let p = [uv[0] * scale[0], uv[1] * scale[1]];
                let near = |i: &u32| {
                    let q = at[*i as usize];
                    (q[0] - p[0]).abs() + (q[1] - p[1]).abs() < 1e-7
                };
                let i = known
                    .get(&id)
                    .copied()
                    .filter(near)
                    .unwrap_or(at.len() as u32);
                if i as usize == at.len() {
                    at.push(p);
                    points.push(self.points[id as usize]);
                    ids.push(id);
                    known.insert(id, i);
                }
                if let Some(l) = list.last() {
                    let q = at[*l as usize];
                    around += (q[0] - p[0]).hypot(q[1] - p[1]);
                }
                list.push(i);
            }
            if list.len() >= 3 {
                lists.push(list);
            }
        }
        let mut mesh = Mesh::new(at, points, lists);
        // Chords of two curves that almost touch may cross, but not by more than the tolerance allows;
        // a face thinner than that may be anything.
        let clean = mesh.overlap().min(mesh.size()) <= self.tol * around;
        if clean && !s.flat() {
            mesh.refine(scale, self.tol, |uv| s.at(uv));
        }
        for p in &mesh.points[ids.len()..] {
            self.points.push(*p);
            ids.push(self.points.len() as u32 - 1);
        }
        let normals: Vec<[f32; 3]> = if s.flat() {
            vec![[0.0; 3]; mesh.at.len()]
        } else {
            let one = |p: &Uv| s.normal([p[0] / scale[0], p[1] / scale[1]], scale);
            mesh.at.iter().map(one).collect()
        };
        for t in mesh.tris {
            let mut n = t.map(|i| normals[i as usize]);
            let mut t = t.map(|i| ids[i as usize]);
            if t[0] == t[1] || t[1] == t[2] || t[2] == t[0] {
                continue; // at a tip
            }
            if !forward {
                t.swap(1, 2);
                n.swap(1, 2);
            }
            self.tris.push((t, face));
            self.normals.push(n);
        }
        if clean { Ok(()) } else { Err(CROSSED.into()) }
    }
    /// Edges without exactly one partner in the opposite direction, and all edges.
    #[cfg(test)]
    pub fn seams(&self) -> (usize, usize) {
        let mut open: HashMap<(u32, u32), i32> = HashMap::new();
        for (t, _) in &self.tris {
            for i in 0..3 {
                let (a, b) = (t[i], t[(i + 1) % 3]);
                *open.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
            }
        }
        (open.values().filter(|n| **n != 0).count(), open.len())
    }
    #[cfg(test)]
    pub fn volume(&self) -> f64 {
        let six = |t: &([u32; 3], u32)| {
            let [a, b, c] = t.0.map(|i| self.points[i as usize]);
            dot(a, cross(b, c))
        };
        self.tris.iter().map(six).sum::<f64>() / 6.0
    }
}
