//! Triangles inside a polygon with holes, refined until they follow a surface. Points on the border are
//! never added or moved, so neighbouring faces keep matching.
use crate::surface::Uv;
use crate::vec::{V, off_chord};
use std::collections::HashMap;

const NONE: u32 = u32::MAX;
/// Points added to one face.
const INNER: usize = 10_000;

fn turn(a: Uv, b: Uv, c: Uv) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
pub fn area(p: impl ExactSizeIterator<Item = Uv> + Clone) -> f64 {
    let next = p.clone().cycle().skip(1);
    p.zip(next)
        .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
        .sum::<f64>()
        / 2.0
}
/// Even-odd rule.
pub fn inside(p: Uv, ring: impl ExactSizeIterator<Item = Uv> + Clone) -> bool {
    let next = ring.clone().cycle().skip(1);
    let hit = |(a, b): &(Uv, Uv)| {
        (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1])
    };
    ring.zip(next).filter(hit).count() % 2 == 1
}

/// Joins every hole to the outside with a bridge that is walked in both directions.
fn bridge(at: &[Uv], outer: Vec<u32>, holes: Vec<Vec<u32>>) -> Vec<u32> {
    let mut ring = outer;
    let right = |h: &Vec<u32>| {
        (0..h.len()).max_by(|&a, &b| at[h[a] as usize][0].total_cmp(&at[h[b] as usize][0]))
    };
    let mut order: Vec<(usize, Vec<u32>)> = holes
        .into_iter()
        .filter_map(|h| Some((right(&h)?, h)))
        .collect();
    let x = |(i, h): &(usize, Vec<u32>)| at[h[*i] as usize][0];
    order.sort_by(|a, b| x(b).total_cmp(&x(a)));
    for (i, h) in order {
        let n = ring.len();
        // A hole that touches the border is joined there.
        let touch = |c: &u32| ring.iter().position(|r| r == c);
        if let Some((i, to)) = (0..h.len()).find_map(|i| Some((i, touch(&h[i])?))) {
            let mut joined = ring[..=to].to_vec();
            joined.extend_from_slice(&h[i + 1..]);
            joined.extend_from_slice(&h[..i]);
            joined.extend_from_slice(&ring[to..]);
            ring = joined;
            continue;
        }
        let m = at[h[i] as usize];
        let p = |k: usize| at[ring[k % n] as usize];
        // The nearest edge to the right, and its end that is further right.
        let mut best: Option<(f64, usize)> = None;
        for k in 0..n {
            let (a, b) = (p(k), p(k + 1));
            if a[1] <= m[1] && b[1] > m[1] {
                let x = a[0] + (b[0] - a[0]) * (m[1] - a[1]) / (b[1] - a[1]);
                if x >= m[0] && best.is_none_or(|b| x < b.0) {
                    // A corner hit exactly is itself the one in view.
                    let start = a[1] == m[1] || a[0] > b[0];
                    best = Some((x, if start { k } else { (k + 1) % n }));
                }
            }
        }
        let eps = 1e-12 * (0..n).map(|k| p(k)[0] - m[0]).fold(0.0, f64::max).powi(2);
        let gap = |q: Uv| (q[0] - m[0]).powi(2) + (q[1] - m[1]).powi(2);
        let to = match best {
            Some((_, end)) if p(end)[1] == m[1] => end,
            Some((x, end)) => {
                // A corner inside the triangle hides that end; the flattest view wins.
                let (hit, e) = ([x, m[1]], p(end));
                let tri = if e[1] > m[1] {
                    [m, hit, e]
                } else {
                    [m, e, hit]
                };
                let hides = |&k: &usize| {
                    let q = p(k);
                    turn(p(k + n - 1), q, p(k + 1)) <= 0.0
                        && q != e
                        && (m[0]..=x.max(e[0])).contains(&q[0])
                        && (0..3).all(|i| turn(tri[i], tri[(i + 1) % 3], q) >= -eps)
                };
                // Rounded: of corners in one line the nearest is the one in view.
                let slope = |q: Uv| ((q[1] - m[1]).abs() / (q[0] - m[0]).max(1e-300) * 1e9).round();
                let near = |a: &usize, b: &usize| {
                    let (a, b) = (p(*a), p(*b));
                    slope(a)
                        .total_cmp(&slope(b))
                        .then(gap(a).total_cmp(&gap(b)))
                };
                (0..n).filter(hides).min_by(near).unwrap_or(end)
            }
            // The hole is not inside: broken input, still joined so that no border is lost.
            None => (0..n)
                .min_by(|a, b| gap(p(*a)).total_cmp(&gap(p(*b))))
                .unwrap_or(0),
        };
        // Of several copies of the corner take the one whose angle contains the hole.
        let same = |k: &usize| ring[*k] == ring[to];
        let open = |k: &usize| {
            let (a, q, b) = (p(k + n - 1), p(*k), p(k + 1));
            if turn(a, q, b) > 0.0 {
                turn(a, q, m) > 0.0 && turn(q, b, m) > 0.0
            } else {
                turn(a, q, m) > 0.0 || turn(q, b, m) > 0.0
            }
        };
        let to = (0..n).filter(same).find(open).unwrap_or(to);
        let mut joined = Vec::with_capacity(n + h.len() + 2);
        joined.extend_from_slice(&ring[..=to]);
        joined.extend_from_slice(&h[i..]);
        joined.extend_from_slice(&h[..=i]);
        joined.extend_from_slice(&ring[to..]);
        ring = joined;
    }
    ring
}

/// Separates the parts of a ring that only meet in a corner.
fn split(at: &[Uv], ring: Vec<u32>) -> Vec<Vec<u32>> {
    let size = |r: &[u32]| area(r.iter().map(|i| at[*i as usize]));
    let (mut open, mut out) = (vec![ring], Vec::new());
    while let Some(ring) = open.pop() {
        let mut seen: HashMap<u32, usize> = HashMap::new();
        let mut whole = None;
        let mut cut = None;
        for (j, c) in ring.iter().enumerate() {
            let Some(i) = seen.insert(*c, j) else {
                continue;
            };
            let whole = *whole.get_or_insert_with(|| size(&ring));
            let part = size(&ring[i..j]);
            // A hole and its bridge have a negative part and stay.
            if part > 0.0 && whole - part > 0.0 {
                cut = Some((i, j));
                break;
            }
        }
        match cut {
            Some((i, j)) => {
                open.push(ring[i..j].to_vec());
                open.push([&ring[..i], &ring[j..]].concat());
            }
            None => out.push(ring),
        }
    }
    out
}

/// Cuts a counter-clockwise ring into triangles. Always uses every edge of the ring exactly once, so some
/// triangles are upside down if the ring crosses itself.
fn clip(at: &[Uv], ring: &[u32]) -> Vec<[u32; 3]> {
    let n = ring.len();
    let mut out = Vec::with_capacity(n.saturating_sub(2));
    let p = |i: usize| at[ring[i] as usize];
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for i in 0..n {
        for k in 0..2 {
            (lo[k], hi[k]) = (lo[k].min(p(i)[k]), hi[k].max(p(i)[k]));
        }
    }
    let eps = 1e-13 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2));
    let mut prev: Vec<usize> = (0..n).map(|i| (i + n - 1) % n).collect();
    let mut next: Vec<usize> = (0..n).map(|i| (i + 1) % n).collect();
    let mut alive = vec![true; n];
    // Only corners that are not convex can lie inside an ear.
    let mut dents: Vec<usize> = (0..n)
        .filter(|&i| turn(p(prev[i]), p(i), p(next[i])) <= eps)
        .collect();
    let (mut i, mut left, mut tried, mut level) = (0, n, 0, 0);
    while left > 3 {
        let (a, c) = (prev[i], next[i]);
        let (pa, pb, pc) = (p(a), p(i), p(c));
        let t = turn(pa, pb, pc);
        let blocked = || {
            dents.iter().any(|&d| {
                let q = p(d);
                if !alive[d] || d == a || d == i || d == c {
                    return false;
                }
                // Another corner on the same place blocks if its own border runs into the ear.
                let corners = [(pa, pb, pc), (pb, pc, pa), (pc, pa, pb)];
                if let Some((o, r, l)) = corners.into_iter().find(|t| t.0 == q) {
                    let into = |k: usize| turn(o, r, p(k)) > eps && turn(o, l, p(k)) < -eps;
                    return into(prev[d]) || into(next[d]);
                }
                turn(pc, pa, q) >= -eps && turn(pa, pb, q) >= -eps && turn(pb, pc, q) >= -eps
            })
        };
        let ear = match level {
            // There and back again encloses nothing.
            0 => ring[a] == ring[c] || (t > eps && !blocked()),
            // Flat corners remain when points of one line are left over.
            1 => t.abs() <= eps,
            2 => t > 0.0,
            _ => true,
        };
        if !ear {
            (i, tried) = (c, tried + 1);
            if tried > left {
                (level, tried) = (level + 1, 0);
            }
            continue;
        }
        out.push([ring[a], ring[i], ring[c]]);
        alive[i] = false;
        (next[a], prev[c]) = (c, a);
        (left, tried, level) = (left - 1, 0, 0);
        dents.retain(|&d| {
            alive[d] && ((d != a && d != c) || turn(p(prev[d]), p(d), p(next[d])) <= eps)
        });
        // Going on two corners further avoids long fans.
        i = next[c];
    }
    if n >= 3 {
        out.push([ring[prev[i]], ring[i], ring[next[i]]]);
    }
    out
}

pub struct Mesh {
    pub at: Vec<Uv>,
    pub points: Vec<V>,
    pub tris: Vec<[u32; 3]>,
    /// The triangle behind the edge that starts at the same corner.
    behind: Vec<[u32; 3]>,
    fresh: Vec<bool>,
}
impl Mesh {
    /// The first ring is the outside, counter-clockwise; the others are holes, clockwise.
    pub fn new(at: Vec<Uv>, points: Vec<V>, mut rings: Vec<Vec<u32>>) -> Mesh {
        if rings.is_empty() {
            rings.push(Vec::new());
        }
        let outer = rings.remove(0);
        let ring = bridge(&at, outer, rings);
        let tris = split(&at, ring).iter().flat_map(|r| clip(&at, r)).collect();
        Mesh {
            at,
            points,
            behind: Vec::new(),
            fresh: Vec::new(),
            tris,
        }
    }
    /// Area of the triangles that are upside down; more than 0 if the border crosses itself.
    pub fn overlap(&self) -> f64 {
        let size = |t: &[u32; 3]| turn(self.p(t[0]), self.p(t[1]), self.p(t[2])) / 2.0;
        self.tris.iter().map(|t| (-size(t)).max(0.0)).sum()
    }
    /// Signed area.
    pub fn size(&self) -> f64 {
        let size = |t: &[u32; 3]| turn(self.p(t[0]), self.p(t[1]), self.p(t[2])) / 2.0;
        self.tris.iter().map(size).sum()
    }
    fn connect(&mut self) {
        let mut open: HashMap<(u32, u32), (usize, usize)> =
            HashMap::with_capacity(self.tris.len() * 2);
        self.behind = vec![[NONE; 3]; self.tris.len()];
        for t in 0..self.tris.len() {
            for i in 0..3 {
                let (a, b) = (self.tris[t][i], self.tris[t][(i + 1) % 3]);
                if let Some((o, k)) = open.remove(&(b, a)) {
                    self.behind[t][i] = o as u32;
                    self.behind[o][k] = t as u32;
                } else {
                    open.insert((a, b), (t, i));
                }
            }
        }
    }
    fn p(&self, i: u32) -> Uv {
        self.at[i as usize]
    }
    /// The triangle behind edge `i` of `t`, and the edge's place in it.
    fn other(&self, t: usize, i: usize) -> Option<(usize, usize)> {
        let o = self.behind[t][i];
        let k = self.behind.get(o as usize)?;
        // Two triangles may share two edges; the corners tell them apart.
        let a = self.tris[t][i];
        let k = (0..3).find(|&j| k[j] == t as u32 && self.tris[o as usize][(j + 1) % 3] == a)?;
        Some((o as usize, k))
    }
    fn set(&mut self, t: usize, tri: [u32; 3], behind: [u32; 3]) {
        self.tris[t] = tri;
        self.behind[t] = behind;
        self.fresh[t] = true;
        for (i, o) in behind.into_iter().enumerate() {
            let (a, b) = (tri[i], tri[(i + 1) % 3]);
            let Some(u) = self.tris.get(o as usize) else {
                continue;
            };
            if let Some(j) = (0..3).find(|&j| u[j] == b && u[(j + 1) % 3] == a) {
                self.behind[o as usize][j] = t as u32;
            }
        }
    }
    /// Turns edges until every one is the better diagonal (Delaunay).
    fn settle(&mut self, mut stack: Vec<usize>) {
        let mut budget = 200 * self.tris.len() + 1000;
        while let Some(t) = stack.pop() {
            for i in 0..3 {
                let Some((o, k)) = self.other(t, i) else {
                    continue;
                };
                let [a, b, c] = [0, 1, 2].map(|j| self.tris[t][(i + j) % 3]);
                let d = self.tris[o][(k + 2) % 3];
                let (pa, pb, pc, pd) = (self.p(a), self.p(b), self.p(c), self.p(d));
                // Sum of the angles opposite to the edge above 180°.
                let cosine =
                    |q: Uv| (pa[0] - q[0]) * (pb[0] - q[0]) + (pa[1] - q[1]) * (pb[1] - q[1]);
                let (s1, s2) = (turn(pa, pb, pc), turn(pb, pa, pd));
                let (c1, c2) = (cosine(pc), cosine(pd));
                let size = (s1.abs() + c1.abs()) * (s2.abs() + c2.abs());
                let worse = s1 * c2 + s2 * c1 < -1e-10 * size;
                if !worse || turn(pa, pd, pc) <= 0.0 || turn(pd, pb, pc) <= 0.0 || budget == 0 {
                    continue;
                }
                budget -= 1;
                let (tb, ob) = (self.behind[t], self.behind[o]);
                let (bc, ca) = (tb[(i + 1) % 3], tb[(i + 2) % 3]);
                let (ad, db) = (ob[(k + 1) % 3], ob[(k + 2) % 3]);
                self.set(t, [a, d, c], [ad, o as u32, ca]);
                self.set(o, [d, b, c], [db, bc, t as u32]);
                stack.extend([o, t]);
                break;
            }
        }
    }
    /// Adds points where an edge leaves the surface by more than `tol`.
    pub fn refine(&mut self, scale: Uv, tol: f64, surface: impl Fn(Uv) -> V) {
        self.connect();
        self.fresh = vec![true; self.tris.len()];
        self.settle((0..self.tris.len()).collect());
        self.fresh.fill(true);
        let start = self.at.len();
        for _ in 0..40 {
            let mut changed = false;
            let mut t = 0;
            while t < self.tris.len() {
                if !std::mem::take(&mut self.fresh[t]) {
                    t += 1;
                    continue;
                }
                for i in 0..3 {
                    let Some((o, k)) = self.other(t, i) else {
                        continue;
                    };
                    let [a, b, c] = [0, 1, 2].map(|j| self.tris[t][(i + j) % 3]);
                    let (pa, pb) = (self.p(a), self.p(b));
                    let mid = [(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0];
                    let point = surface([mid[0] / scale[0], mid[1] / scale[1]]);
                    let ends = (self.points[a as usize], self.points[b as usize]);
                    let short = (pa[0] - pb[0]).hypot(pa[1] - pb[1]) < tol;
                    if short || off_chord(point, ends.0, ends.1) <= tol {
                        continue;
                    }
                    if self.at.len() - start >= INNER {
                        return;
                    }
                    let d = self.tris[o][(k + 2) % 3];
                    let m = self.at.len() as u32;
                    self.at.push(mid);
                    self.points.push(point);
                    let (tb, ob) = (self.behind[t], self.behind[o]);
                    let (bc, ca) = (tb[(i + 1) % 3], tb[(i + 2) % 3]);
                    let (ad, db) = (ob[(k + 1) % 3], ob[(k + 2) % 3]);
                    let (x, y) = (self.tris.len(), self.tris.len() + 1);
                    self.tris.extend([[0; 3]; 2]);
                    self.behind.extend([[NONE; 3]; 2]);
                    self.fresh.extend([true; 2]);
                    self.set(t, [a, m, c], [o as u32, x as u32, ca]);
                    self.set(x, [m, b, c], [y as u32, bc, t as u32]);
                    self.set(o, [m, a, d], [t as u32, ad, y as u32]);
                    self.set(y, [b, m, d], [x as u32, o as u32, db]);
                    self.settle(vec![t, x, o, y]);
                    changed = true;
                    break;
                }
                t += 1;
            }
            if !changed {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ring(n: u32, r: f64, c: Uv, first: u32, back: bool) -> (Vec<Uv>, Vec<u32>) {
        let at = |i: u32| {
            let a = f64::from(i) / f64::from(n) * std::f64::consts::TAU;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        };
        let mut ids: Vec<u32> = (first..first + n).collect();
        if back {
            ids.reverse();
        }
        ((0..n).map(at).collect(), ids)
    }
    #[test]
    fn holes_stay_open_and_the_area_is_exact() {
        let (mut at, outer) = (
            vec![
                [0.0, 0.0],
                [5.0, 0.0],
                [10.0, 0.0],
                [10.0, 10.0],
                [0.0, 10.0],
            ],
            (0..5).collect(),
        );
        let (mut rings, mut want) = (vec![outer], 100.0);
        for x in 0..4 {
            for y in 0..4 {
                let c = [2.0 + 2.0 * f64::from(x), 2.0 + 2.0 * f64::from(y)];
                let (p, r) = ring(12, 0.8, c, at.len() as u32, true);
                want -= area(p.iter().copied());
                at.extend(p);
                rings.push(r);
            }
        }
        let points = vec![[0.0; 3]; at.len()];
        let mut m = Mesh::new(at, points, rings);
        let sum = |m: &Mesh| -> f64 {
            let t = m.tris.iter().map(|t| turn(m.p(t[0]), m.p(t[1]), m.p(t[2])));
            t.inspect(|a| assert!(*a > -1e-12, "{a}")).sum::<f64>() / 2.0
        };
        assert!((sum(&m) - want).abs() < 1e-9);
        // Delaunay keeps the area; a bulge adds points but never on the border.
        let n = m.at.len();
        m.refine([1.0; 2], 0.05, |p| [p[0], p[1], 0.0]);
        assert!((sum(&m) - want).abs() < 1e-9);
        let bulge = |p: Uv| [p[0], p[1], 0.05 * p[0] * (10.0 - p[0])];
        m.points = m.at.iter().map(|p| bulge(*p)).collect();
        m.refine([1.0; 2], 0.02, bulge);
        assert!(m.at.len() > n && (sum(&m) - want).abs() < 1e-9);
    }
    #[test]
    fn a_ring_that_crosses_itself_is_reported() {
        let at = vec![[0.0, 0.0], [9.0, 0.0], [1.0, 4.0], [3.0, 4.0], [0.0, 1.0]];
        let m = Mesh::new(at, vec![[0.0; 3]; 5], vec![(0..5).collect()]);
        assert!(m.overlap() > 0.1 && m.tris.len() == 3);
    }
}
