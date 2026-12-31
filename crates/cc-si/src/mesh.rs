//! Copper as a net of resistors on a grid.
//!
//! A node is one connected piece of copper within one cell, so pieces that a gap separates never touch, however narrow
//! the gap is. Between two cells the copper on their common side counts: a resistor of (distance / copper width)
//! squares. A straight strip has its exact resistance at any angle and position that way, however wide the cells are.
use crate::drop::Joined;
use cc_geom::ops;
use cc_model::*;
use std::collections::HashMap;

/// Places of the lines in nm. They lie beside whole numbers, each axis by another part, so no corner of the copper is
/// on a line and no slanted edge at 45 degrees goes through a crossing of two.
#[derive(Clone)]
pub struct Grid {
    pub lines: [Vec<i64>; 2],
}
const BESIDE: [f64; 2] = [0.5, 0.3];
impl Grid {
    pub fn line(&self, axis: usize, k: usize) -> f64 {
        self.lines[axis].get(k).copied().unwrap_or(0) as f64 + BESIDE[axis]
    }
    /// The first line beyond a place; its cell is the one before.
    fn after(&self, axis: usize, v: f64) -> usize {
        self.lines[axis].partition_point(|l| *l as f64 + BESIDE[axis] <= v)
    }
    fn cell(&self, axis: usize, v: f64) -> usize {
        self.after(axis, v).saturating_sub(1)
    }
    pub fn center(&self, c: (usize, usize)) -> Pt {
        let f =
            |axis: usize, i: usize| ((self.line(axis, i) + self.line(axis, i + 1)) / 2.0) as i64;
        Pt::new(f(0, c.0), f(1, c.1))
    }
    /// The same place with every second line.
    pub fn coarser(&self) -> Grid {
        Grid {
            lines: self.lines.each_ref().map(|v| {
                let mut out: Vec<i64> = v.iter().copied().step_by(2).collect();
                if v.len() % 2 == 0 {
                    out.extend(v.last());
                }
                out
            }),
        }
    }
    /// Where a line from `a` to `b` crosses the grid: how far along, the axis, the line, and the place on it.
    pub fn crossings(&self, a: Pt, b: Pt) -> Vec<(f64, usize, usize, f64)> {
        let (a, b) = (real(a), real(b));
        let mut out = Vec::new();
        for axis in [0, 1] {
            let (from, to) = (a[axis].min(b[axis]), a[axis].max(b[axis]));
            for k in self.after(axis, from)..self.after(axis, to) {
                let t = (self.line(axis, k) - a[axis]) / (b[axis] - a[axis]);
                out.push((t, axis, k, a[1 - axis] + (b[1 - axis] - a[1 - axis]) * t));
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }
}
fn real(p: Pt) -> [f64; 2] {
    [p.x.0 as f64, p.y.0 as f64]
}
/// Copper on the side between two cells.
#[derive(Clone, Copy)]
pub struct Side {
    pub nodes: [usize; 2],
    pub axis: usize,
    pub width: f64,
    /// From the middle of one cell to that of the other; less where the edge of a pad lies between the two.
    pub gap: f64,
    row: usize,
}
/// Copper along a grid line without a break: a cut through it.
pub struct Cut {
    pub axis: usize,
    pub line: usize,
    pub from: f64,
    pub to: f64,
    pub sides: std::ops::Range<usize>,
}
/// A piece of an edge within one cell, and the node whose copper it bounds.
type Piece = ([f64; 2], [f64; 2], usize);
pub struct Layer {
    pub id: LayerId,
    /// The cell of each node.
    pub nodes: Vec<(usize, usize)>,
    pub sides: Vec<Side>,
    /// Sorted by axis, line and place.
    pub cuts: Vec<Cut>,
    pieces: HashMap<(usize, usize), Vec<Piece>>,
}
impl Layer {
    pub fn new(id: LayerId, polys: &[Poly], g: &Grid) -> Self {
        // Walk the rings: every crossing is a hit, and the edge from one hit to the next stays in one cell.
        struct Hit {
            axis: usize,
            line: usize,
            at: f64,
            up: bool,
        }
        let mut hits: Vec<Hit> = Vec::new();
        // The hits before and after a piece of edge; none for a ring within one cell.
        type Bound = ((usize, usize), [f64; 2], [f64; 2], Option<(usize, usize)>);
        let mut edges: Vec<Bound> = Vec::new();
        for p in polys {
            for (n, r) in std::iter::once(&p.outer).chain(&p.holes).enumerate() {
                let Some(start) = r.first().map(|p| real(*p)) else {
                    continue;
                };
                let mut cell = [g.cell(0, start[0]), g.cell(1, start[1])];
                let (first, edge) = (hits.len(), edges.len());
                for (a, b) in r.iter().zip(r.iter().cycle().skip(1)) {
                    let (from, to) = (real(*a), real(*b));
                    let mut last = from;
                    for (_, axis, line, at) in g.crossings(*a, *b) {
                        let up = to[axis] > from[axis];
                        let mut here = [at; 2];
                        here[axis] = g.line(axis, line);
                        edges.push(((cell[0], cell[1]), last, here, Some((hits.len(), 0))));
                        hits.push(Hit { axis, line, at, up });
                        cell[axis] = if up { line } else { line.saturating_sub(1) };
                        last = here;
                    }
                    edges.push(((cell[0], cell[1]), last, to, Some((hits.len(), 0))));
                }
                let count = hits.len() - first;
                for e in &mut edges[edge..] {
                    // Counted from the hit that ends the piece; the ring closes on itself.
                    let next = e.3.map_or(0, |b| b.0 - first);
                    e.3 = (count > 0)
                        .then(|| (first + (next + count - 1) % count, first + next % count));
                }
                if count == 0 && n > 0 {
                    // A hole within a cell separates nothing.
                    edges.truncate(edge);
                }
            }
        }
        // Along each line the hits take turns: into the copper, out of it.
        let mut order: Vec<usize> = (0..hits.len()).collect();
        order.sort_by(|a, b| {
            let (a, b) = (&hits[*a], &hits[*b]);
            (a.axis, a.line)
                .cmp(&(b.axis, b.line))
                .then(a.at.total_cmp(&b.at))
        });
        let mut side_of = vec![0; hits.len()];
        let (mut sides, mut cuts) = (Vec::new(), Vec::new());
        // Sides that meet where two lines cross within the copper.
        let mut corners: HashMap<(usize, usize), [Option<usize>; 4]> = HashMap::new();
        for w in order.as_chunks::<2>().0 {
            let (axis, line) = (hits[w[0]].axis, hits[w[0]].line);
            let (from, to) = (hits[w[0]].at, hits[w[1]].at);
            let other = 1 - axis;
            let rows = g.cell(other, from)..g.cell(other, to) + 1;
            let start = sides.len();
            for row in rows.clone() {
                let (low, high) = (g.line(other, row), g.line(other, row + 1));
                if row > rows.start {
                    let key = if axis == 0 { (line, row) } else { (row, line) };
                    corners.entry(key).or_default()[2 * axis + 1] = Some(sides.len());
                    corners.entry(key).or_default()[2 * axis] = Some(sides.len() - 1);
                }
                sides.push(Side {
                    nodes: [2 * sides.len(), 2 * sides.len() + 1],
                    axis,
                    width: (to.min(high) - from.max(low)).max(0.0),
                    gap: (g.line(axis, line + 1) - g.line(axis, line.saturating_sub(1))) / 2.0,
                    row,
                });
            }
            side_of[w[0]] = start;
            side_of[w[1]] = sides.len() - 1;
            cuts.push(Cut {
                axis,
                line,
                from,
                to,
                sides: start..sides.len(),
            });
        }
        let lone = edges.iter().filter(|e| e.3.is_none()).count();
        let mut same = Joined::new(2 * sides.len() + lone);
        for c in corners.values() {
            // Above and below the crossing, left and right of it; each side has a half in two of the four cells.
            let [Some(above), Some(below), Some(left), Some(right)] = *c else {
                continue;
            };
            same.join(2 * above, 2 * left);
            same.join(2 * above + 1, 2 * right);
            same.join(2 * below, 2 * left + 1);
            same.join(2 * below + 1, 2 * right + 1);
        }
        // The half of a side in the cell that an edge leaves, or enters, at a hit.
        let half = |h: usize, enters: bool| 2 * side_of[h] + usize::from(hits[h].up == enters);
        let mut alone = 2 * sides.len();
        let mut ends = Vec::with_capacity(edges.len());
        let mut last = None;
        for (cell, a, _, bound) in &edges {
            ends.push(match bound {
                Some((before, after)) => {
                    same.join(half(*before, true), half(*after, false));
                    half(*before, true)
                }
                None => {
                    // The edges of one ring follow each other.
                    if last != Some((*cell, *a)) {
                        alone += 1;
                    }
                    alone - 1
                }
            });
            last = bound.is_none().then_some((*cell, edges[ends.len() - 1].2));
        }
        let mut nodes = Vec::new();
        let mut number: Vec<Option<usize>> = vec![None; 2 * sides.len() + lone];
        let mut node = |half: usize, cell: (usize, usize)| {
            let n = &mut number[same.find(half)];
            *n.get_or_insert_with(|| {
                nodes.push(cell);
                nodes.len() - 1
            })
        };
        for c in &cuts {
            for s in &mut sides[c.sides.clone()] {
                let cell = |line: usize| {
                    if c.axis == 0 {
                        (line, s.row)
                    } else {
                        (s.row, line)
                    }
                };
                s.nodes = [
                    node(s.nodes[0], cell(c.line.saturating_sub(1))),
                    node(s.nodes[1], cell(c.line)),
                ];
            }
        }
        let mut pieces: HashMap<_, Vec<Piece>> = HashMap::new();
        for ((cell, a, b, _), half) in edges.into_iter().zip(ends) {
            pieces
                .entry(cell)
                .or_default()
                .push((a, b, node(half, cell)));
        }
        Layer {
            id,
            nodes,
            sides,
            cuts,
            pieces,
        }
    }
    /// The cut through the copper at a place on a grid line.
    pub fn cut(&self, axis: usize, line: usize, at: f64) -> Option<usize> {
        let i = self.cuts.partition_point(|c| {
            (c.axis, c.line) < (axis, line) || ((c.axis, c.line) == (axis, line) && c.from <= at)
        });
        let c = self.cuts.get(i.checked_sub(1)?)?;
        ((c.axis, c.line) == (axis, line) && at <= c.to).then(|| i - 1)
    }
    /// The node of the copper at a point, which must be on copper.
    pub fn at(&self, g: &Grid, p: Pt) -> Option<usize> {
        let p = real(p);
        let cell = (g.cell(0, p[0]), g.cell(1, p[1]));
        // To the left there is an edge of the same copper, or the side of the cell.
        let left = |(a, b, n): &Piece| {
            let x = a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]);
            ((a[1] > p[1]) != (b[1] > p[1]) && x <= p[0]).then_some((x, *n))
        };
        let edge = self
            .pieces
            .get(&cell)
            .into_iter()
            .flatten()
            .filter_map(left);
        if let Some((_, n)) = edge.max_by(|a, b| a.0.total_cmp(&b.0)) {
            return Some(n);
        }
        let c = &self.cuts[self.cut(0, cell.0, p[1])?];
        let s = &self.sides[c.sides.clone()];
        s.iter().find(|s| s.row == cell.1).map(|s| s.nodes[1])
    }
    /// Cells with their middle in a box.
    pub fn within(g: &Grid, lo: Pt, hi: Pt) -> impl Iterator<Item = (usize, usize)> {
        let (a, b) = (real(lo), real(hi));
        let (xs, ys) = (
            g.cell(0, a[0])..=g.cell(0, b[0]),
            g.cell(1, a[1])..=g.cell(1, b[1]),
        );
        xs.flat_map(move |i| ys.clone().map(move |j| (i, j)))
    }
}
/// A track or a round spot (`a == b`) as a polygon.
pub fn capsule(a: Pt, b: Pt, r: f64) -> Poly {
    use std::f64::consts::PI;
    const N: u32 = 12;
    let dir = ((b.y.0 - a.y.0) as f64).atan2((b.x.0 - a.x.0) as f64);
    let end = |c: Pt, from: f64| {
        (0..=N).map(move |i| {
            let (s, k) = (from + PI * f64::from(i) / f64::from(N)).sin_cos();
            c + Pt::new((r * k).round() as i64, (r * s).round() as i64)
        })
    };
    let outer = end(b, dir - PI / 2.0).chain(end(a, dir + PI / 2.0));
    Poly {
        outer: outer.collect(),
        holes: Vec::new(),
    }
}
pub fn area(polys: &[Poly]) -> f64 {
    let ring = |r: &Vec<Pt>| {
        let o = r.first().copied().unwrap_or_default();
        let twice: i128 = r.windows(2).map(|w| cc_geom::cross(o, w[0], w[1])).sum();
        twice.abs() as f64 / 2.0
    };
    let one = |p: &Poly| ring(&p.outer) - p.holes.iter().map(ring).sum::<f64>();
    polys.iter().map(one).sum()
}
pub fn union(v: &[Poly]) -> Vec<Poly> {
    ops::union(v)
}
