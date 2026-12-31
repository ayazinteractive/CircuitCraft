//! DC drop and current density of one net: its copper as resistors, solved by ngspice.
//!
//! Current goes in and out over whole pads, a plated pad with its pin and solder is one piece on all layers, and the
//! return through another net is not part of it: that is a net of its own.
use crate::mesh::{Grid, Layer, Side, area, capsule, union};
use crate::{Covered, PadCopper, along, pads, stack, stale};
use cc_geom::{Nm, Poly, Pt, dist, in_ring};
use cc_model::{Board, Cancel, Finding, Item, LayerId, PowerNet, Severity, TrackId, ViaId};
use cc_model::{FootprintId, flatten};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

/// Ohm metres of copper at 20 °C, and its change per °C.
const RHO: f64 = 1.724e-8;
const PER_DEGREE: f64 = 0.003_93;
/// Cells of the fine mesh, about; the coarse one, with cells twice as wide, has a quarter to a half of them.
const CELLS: f64 = 28_000.0;
/// Narrowest and widest cell of the fine mesh.
const NARROW: f64 = 20_000.0;
const WIDE: f64 = 5_000_000.0;
/// How fast cells get wider away from a pad: nm per nm.
const GROW: f64 = 0.35;
/// Narrow places that get a line of the mesh.
const WAISTS: usize = 40;
/// Narrow places that are listed.
const NECKS: usize = 20;
/// A cut is that of one track when it is no wider than this many times the track.
const ALONE: f64 = 1.15;

pub const RESISTANCE: &str = "Copper 1.724e-8 ohm m at 20 °C, +0.393 % per °C; tracks, pours and pads as a square mesh, \
    vias as plated barrels; solved by ngspice. Mesh error: the difference to a mesh with cells twice as wide. \
    Copper that a gap separates stays apart however narrow the gap is; a neck counts by its width where a line of the mesh crosses it";
pub const LIMIT: &str = "Current limit: curve fit of the IPC-2152 universal chart (smps.us), \
    area[mil²] = (117.555 dT^-0.913 + 1.15) I^(0.84 dT^-0.108 + 1.159), for dT from 2 to 100 °C; one track alone in \
    still air, no planes nearby. The standard itself has only charts. Other copper is judged where a line of the mesh cuts \
    it and at its 40 narrowest places for their current; the crowding around a pad or via is not judged";
pub const LEFT_OUT: &str =
    "The current that comes back through another net is not included: check that net too";

/// Most current through a cross-section (mm²) that gets `rise` °C warmer than the board.
pub fn limit(area: f64, rise: f64) -> f64 {
    let rise = rise.clamp(2.0, 100.0);
    let mil = area / 6.4516e-4;
    (mil / (117.555 * rise.powf(-0.913) + 1.15)).powf(1.0 / (0.84 * rise.powf(-0.108) + 1.159))
}
pub fn resistivity(temperature: f64) -> f64 {
    RHO * (1.0 + PER_DEGREE * (temperature - 20.0))
}

/// Amperes, volts and mm.
#[derive(Clone, Debug, Serialize)]
pub struct Load {
    #[serde(skip)]
    pub footprint: FootprintId,
    #[serde(skip)]
    pub number: String,
    pub pad: String,
    pub at: Pt,
    pub amps: f64,
    pub volts: f64,
    pub drop: f64,
    /// How far off the drop may be because of the mesh.
    pub error: f64,
}
#[derive(Clone, Debug, Serialize)]
pub struct Source {
    pub pad: String,
    pub volts: f64,
    pub amps: f64,
}
#[derive(Clone, Debug, Serialize)]
pub struct Carrier {
    /// The track or via; a zone or the net itself for any other copper.
    pub item: Item,
    pub at: Pt,
    pub layer: Option<LayerId>,
    /// Of the track, the hole of the via, or the copper across the current.
    pub width: f64,
    pub amps: f64,
    pub limit: f64,
}
impl Carrier {
    pub fn share(&self) -> f64 {
        self.amps / self.limit
    }
}
/// For drawing: `cells` are column, row, volts and amperes per mm of width; column i lies between lines i and i + 1.
#[derive(Clone, Debug, Serialize)]
pub struct Map {
    pub layer: LayerId,
    pub columns: Vec<i64>,
    pub rows: Vec<i64>,
    pub cells: Vec<(usize, usize, f64, f64)>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Largest drop first.
    pub loads: Vec<Load>,
    pub sources: Vec<Source>,
    /// Closest to the limit first.
    pub tracks: Vec<Carrier>,
    pub vias: Vec<Carrier>,
    /// Narrow places of pours and of copper that is no single track.
    pub necks: Vec<Carrier>,
    /// Tracks without a figure, because no line of the mesh crosses them on their own.
    pub unmeasured: usize,
    /// Lost in the copper, in watts.
    pub watts: f64,
    /// Widest of the fine cells in mm, and how many there are.
    pub cell: f64,
    pub cells: usize,
    #[serde(skip)]
    pub map: Vec<Map>,
}

/// The copper of the net on one layer.
struct Sheet {
    layer: LayerId,
    /// Ohms per square.
    square: f64,
    polys: Vec<Poly>,
    covered: Covered,
    waists: Vec<Waist>,
}
/// Where the copper is narrower than on both sides, seen along one axis: a cut there shows what it carries.
struct Waist {
    /// The cut runs along a line of this axis, at this place.
    axis: usize,
    at: i64,
    middle: Pt,
    width: f64,
}
fn waists(polys: &[Poly]) -> Vec<Waist> {
    let turn = |p: &Pt| Pt { x: p.y, y: p.x };
    let turned = |r: &Vec<Pt>| r.iter().map(turn).collect::<Vec<Pt>>();
    let other: Vec<Poly> = polys
        .iter()
        .map(|p| Poly {
            outer: turned(&p.outer),
            holes: p.holes.iter().map(turned).collect(),
        })
        .collect();
    let mut out = Vec::new();
    // Lines of axis 1 run along x: the edges that reach furthest into the copper along x decide there.
    for (axis, polys) in [(1, polys), (0, &other[..])] {
        let covered = Covered::new(polys.iter());
        for r in polys
            .iter()
            .flat_map(|p| std::iter::once(&p.outer).chain(&p.holes))
        {
            let mut r = r.clone();
            r.dedup();
            let n = r.len();
            for i in 0..n {
                // An edge across, or a single corner, with the ring going back on both sides of it.
                let (a, mut j) = (r[i], (i + 1) % n);
                if r[(i + n - 1) % n].x == a.x {
                    continue;
                }
                while r[j].x == a.x && j != i {
                    j = (j + 1) % n;
                }
                let (before, after) = (r[(i + n - 1) % n], r[j]);
                if (before.x > a.x) != (after.x > a.x) {
                    continue;
                }
                let end = r[(j + n - 1) % n];
                let into = if before.x > a.x { -100 } else { 100 };
                let p = Pt::new(a.x.0 + into, (a.y.0 + end.y.0) / 2);
                if !covered.contains(p) {
                    continue;
                }
                let (left, right) = covered.reach(p);
                let width = left + right;
                if width.is_finite() {
                    let q = Pt::new(p.x.0 + ((right - left) / 2.0) as i64, p.y.0);
                    out.push(Waist {
                        axis,
                        at: p.y.0,
                        middle: if axis == 1 { q } else { turn(&q) },
                        width,
                    });
                }
            }
        }
    }
    out
}
struct Net<'a> {
    b: &'a Board,
    set: &'a PowerNet,
    pads: Vec<PadCopper<'a>>,
    stack: Vec<(LayerId, Nm, f64)>,
    sheets: Vec<Sheet>,
    rho: f64,
}
impl<'a> Net<'a> {
    fn new(
        b: &'a Board,
        set: &'a PowerNet,
        name: &dyn Fn(FootprintId, &str) -> String,
    ) -> Result<Self, String> {
        let pads: Vec<_> = pads(b).filter(|p| *p.net == set.net).collect();
        for t in set.sources.iter().chain(&set.loads) {
            if !pads
                .iter()
                .any(|p| (p.footprint, p.number) == (t.footprint, &t.pad))
            {
                return Err(format!(
                    "Pad {} is not on net {} any more; set the sources and loads of this net again",
                    name(t.footprint, &t.pad),
                    set.net.0
                ));
            }
        }
        if set.sources.is_empty() || set.loads.is_empty() {
            return Err("A net needs at least one source and one load".into());
        }
        if stale(b) {
            return Err("The copper zones are not filled; run pour.fill first".into());
        }
        let stack = stack(b);
        if stack.iter().any(|l| l.1.0 <= 0)
            || stack.windows(2).any(|w| w[1].2 - w[0].2 <= w[0].1.0 as f64)
        {
            return Err("The layer stack has a copper layer or a dielectric without a thickness; set it with board.stackup".into());
        }
        let rho = resistivity(set.temperature);
        let mut sheets = Vec::new();
        for (layer, thickness, _) in &stack {
            let mut polys: Vec<Poly> = Vec::new();
            for z in b
                .zones
                .values()
                .filter(|z| !z.keepout && z.net.as_ref() == Some(&set.net))
            {
                polys.extend(z.fill.get(layer).into_iter().flatten().cloned());
            }
            for t in b
                .tracks
                .values()
                .filter(|t| t.layer == *layer && t.net.as_ref() == Some(&set.net))
            {
                let path = flatten(&t.seg);
                let r = t.width.0 as f64 / 2.0;
                polys.extend(path.windows(2).map(|w| capsule(w[0], w[1], r)));
            }
            let ring = |p: &PadCopper| Poly {
                outer: p.ring.clone(),
                holes: Vec::new(),
            };
            // The ring of a via matters only where other copper of the net meets it.
            let boxes: Vec<_> = polys
                .iter()
                .filter_map(|p| bounds(p.outer.iter()))
                .collect();
            polys.extend(pads.iter().filter(|p| p.on(*layer)).map(ring));
            for v in vias(b, set) {
                let r = v.size.0 / 2;
                let near = |b: &(Pt, Pt)| {
                    b.0.x.0 - r <= v.at.x.0
                        && v.at.x.0 <= b.1.x.0 + r
                        && b.0.y.0 - r <= v.at.y.0
                        && v.at.y.0 <= b.1.y.0 + r
                };
                if spans(&stack, v).any(|l| l == *layer) && boxes.iter().any(near) {
                    polys.push(capsule(v.at, v.at, r as f64));
                }
            }
            if !polys.is_empty() {
                let polys = union(&polys);
                sheets.push(Sheet {
                    layer: *layer,
                    square: rho / (thickness.0 as f64 * 1e-9),
                    covered: Covered::new(polys.iter()),
                    waists: waists(&polys),
                    polys,
                });
            }
        }
        Ok(Net {
            b,
            set,
            pads,
            stack,
            sheets,
            rho,
        })
    }
    /// Lines at most `cell` apart, and closer by the pads where current enters or leaves.
    fn grid(&self, cell: f64, scale: f64) -> Grid {
        let all = self
            .sheets
            .iter()
            .flat_map(|s| s.polys.iter().flat_map(|p| &p.outer));
        let (lo, hi) = bounds(all).unwrap_or_default();
        let ends = |p: &&PadCopper| {
            let mut all = self.set.sources.iter().chain(&self.set.loads);
            all.any(|t| (t.footprint, t.pad.as_str()) == (p.footprint, p.number))
        };
        let spots: Vec<(Pt, Pt)> = self
            .pads
            .iter()
            .filter(ends)
            .filter_map(|p| bounds(p.ring.iter()))
            .collect();
        let span = |v: &(Pt, Pt)| {
            [
                (v.0.x.0 as f64, v.1.x.0 as f64),
                (v.0.y.0 as f64, v.1.y.0 as f64),
            ]
        };
        // Three cells across a pad, and one at least between two of them.
        let near: Vec<([(f64, f64); 2], f64)> = spots
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let a = span(a);
                let mut fine = (a[0].1 - a[0].0).min(a[1].1 - a[1].0) / 3.0;
                for b in spots
                    .iter()
                    .enumerate()
                    .filter(|b| b.0 != i)
                    .map(|b| span(b.1))
                {
                    let away = |k: usize| (b[k].0 - a[k].1).max(a[k].0 - b[k].1).max(0.0);
                    fine = fine.min(away(0).max(away(1)) / 1.5);
                }
                (a, (fine.max(NARROW) * scale).min(cell))
            })
            .collect();
        let axis = |k: usize, lo: i64, hi: i64| {
            let mut out = vec![lo - (cell / 3.0) as i64 - 1];
            let mut at = out[0] as f64;
            while at <= hi as f64 {
                let step = near
                    .iter()
                    .map(|(p, fine)| fine + GROW * (p[k].0 - at).max(at - p[k].1).max(0.0));
                at += step.fold(cell, f64::min).max(1000.0);
                out.push(at.round() as i64);
            }
            out
        };
        Grid {
            lines: [axis(0, lo.x.0, hi.x.0), axis(1, lo.y.0, hi.y.0)],
        }
    }
    /// The zone of this net whose copper is there.
    fn zone(&self, layer: LayerId, p: Pt) -> Option<cc_model::ZoneId> {
        let on = |f: &Poly| in_ring(p, &f.outer) && !f.holes.iter().any(|h| in_ring(p, h));
        let mut zones = self
            .b
            .zones
            .iter()
            .filter(|z| z.1.net.as_ref() == Some(&self.set.net));
        zones
            .find(|z| z.1.fill.get(&layer).into_iter().flatten().any(on))
            .map(|z| *z.0)
    }
    /// In a pour or a pad, where a track is not what limits the current.
    fn inside(&self, sheet: usize, p: Pt) -> bool {
        let layer = self.sheets[sheet].layer;
        self.pads.iter().any(|q| q.on(layer) && in_ring(p, &q.ring))
            || self.zone(layer, p).is_some()
    }
    /// The same grid with lines through the waists that a first solution shows closest to their limit.
    fn through_waists(&self, g: &Grid, half: &Grid, rough: &Solved) -> Grid {
        let mut all: Vec<(f64, usize, i64)> = Vec::new();
        for (k, sheet) in self.sheets.iter().enumerate() {
            let dense = density(rough, k, sheet.square);
            let thickness = self
                .stack
                .iter()
                .find(|l| l.0 == sheet.layer)
                .map_or(0.0, |l| l.1.to_mm());
            for w in &sheet.waists {
                let j = rough.layers[k]
                    .at(half, w.middle)
                    .map_or([0.0; 2], |i| dense[i]);
                let width = w.width / 1e6;
                all.push((
                    j[0].hypot(j[1]) * width / limit(width * thickness, self.set.rise),
                    w.axis,
                    w.at,
                ));
            }
        }
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out = g.clone();
        for (_, axis, at) in all.into_iter().take(WAISTS).filter(|w| w.0 > 0.0) {
            let v = &mut out.lines[axis];
            let i = v.partition_point(|l| *l < at);
            // A line this near sees the same.
            let near = |i: Option<usize>| {
                i.and_then(|i| v.get(i))
                    .is_some_and(|l| (l - at).abs() < 20_000)
            };
            if !near(Some(i)) && !near(i.checked_sub(1)) {
                v.insert(i, at);
            }
        }
        out
    }
    fn layers(&self, g: &Grid) -> Vec<Layer> {
        self.sheets
            .iter()
            .map(|s| Layer::new(s.layer, &s.polys, g))
            .collect()
    }
    /// The finest grid that stays within `CELLS`, and its widest cell.
    fn fine(&self, cancel: &Cancel) -> Result<(Grid, f64), String> {
        let all: f64 = self.sheets.iter().map(|s| area(&s.polys)).sum();
        let mut cell = (all / CELLS).sqrt().clamp(NARROW, WIDE);
        let mut scale = 1.0;
        loop {
            stop(cancel)?;
            let g = self.grid(cell, scale);

            let n: usize = self.layers(&g).iter().map(|l| l.nodes.len()).sum();
            // Thin copper needs cells by its length, not by its area.
            let over = n as f64 / CELLS;
            if over <= 1.1 {
                return Ok((g, cell));
            }
            let more = over.sqrt().max(1.1);
            (cell, scale) = (cell * more, scale * more);
        }
    }
}
fn stop(c: &Cancel) -> Result<(), String> {
    if c.is_cancelled() {
        Err("Cancelled".into())
    } else {
        Ok(())
    }
}
fn bounds<'a>(p: impl Iterator<Item = &'a Pt>) -> Option<(Pt, Pt)> {
    p.fold(None, |b, p| {
        let (lo, hi) = b.unwrap_or((*p, *p));
        Some((
            Pt {
                x: lo.x.min(p.x),
                y: lo.y.min(p.y),
            },
            Pt {
                x: hi.x.max(p.x),
                y: hi.y.max(p.y),
            },
        ))
    })
}
fn vias<'a>(b: &'a Board, set: &'a PowerNet) -> impl Iterator<Item = &'a cc_model::Via> {
    b.vias.values().filter(|v| v.net.as_ref() == Some(&set.net))
}
fn spans(stack: &[(LayerId, Nm, f64)], v: &cc_model::Via) -> impl Iterator<Item = LayerId> {
    let at = |l| stack.iter().position(|s| s.0 == l);
    let (a, b) = (
        at(v.from).unwrap_or(0),
        at(v.to).unwrap_or(stack.len().saturating_sub(1)),
    );
    let (a, b) = (a.min(b), a.max(b));
    let v: Vec<LayerId> = stack.iter().take(b + 1).skip(a).map(|s| s.0).collect();
    v.into_iter()
}

/// Groups of nodes that are one.
pub(crate) struct Joined(Vec<usize>);
impl Joined {
    pub fn new(n: usize) -> Self {
        Joined((0..n).collect())
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn add(&mut self) -> usize {
        self.0.push(self.0.len());
        self.0.len() - 1
    }
    pub fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    pub fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a.max(b)] = a.min(b);
    }
}

struct Barrel {
    via: ViaId,
    ends: (usize, usize),
    ohms: f64,
}
struct Solved {
    layers: Vec<Layer>,
    /// Where the nodes of a layer start among all.
    first: Vec<usize>,
    group: Vec<usize>,
    volts: BTreeMap<usize, f64>,
    barrels: Vec<Barrel>,
    loads: Vec<f64>,
    sources: Vec<f64>,
}
impl Solved {
    fn at(&self, node: usize) -> Option<f64> {
        self.volts.get(&self.group[node]).copied()
    }
    /// Current through a side of layer `k`, from its first node to the second.
    fn flow(&self, k: usize, square: f64, side: &Side) -> Option<f64> {
        let [a, b] = side.nodes.map(|n| self.at(self.first[k] + n));
        Some((a? - b?) * side.width / (side.gap * square))
    }
}

fn solve(
    n: &Net,
    g: &Grid,
    mut layers: Vec<Layer>,
    name: &dyn Fn(FootprintId, &str) -> String,
    cancel: &Cancel,
) -> Result<Solved, String> {
    stop(cancel)?;
    let rank = |l: LayerId| n.sheets.iter().position(|s| s.layer == l);
    let mut first = Vec::new();
    let mut count = 0;
    for l in &layers {
        first.push(count);
        count += l.nodes.len();
    }
    let mut group = Joined::new(count);
    let touching: Vec<Vec<Vec<usize>>> = layers
        .iter()
        .map(|l| {
            let mut out = vec![Vec::new(); l.nodes.len()];
            for (i, s) in l.sides.iter().enumerate() {
                s.nodes.iter().for_each(|n| out[*n].push(i));
            }
            out
        })
        .collect();
    // The copper under a shape as one node, and how far its edge is from the cells around it.
    let mut ways: Vec<(usize, usize, f64)> = Vec::new();
    let mut spot =
        |group: &mut Joined, sheet: usize, at: Pt, lo: Pt, hi: Pt, keep: &dyn Fn(Pt) -> bool| {
            let (l, covered) = (&layers[sheet], &n.sheets[sheet].covered);
            let find = |p: Pt| l.at(g, p).filter(|_| covered.contains(p));
            // One node at least for whatever joins there.
            let node = find(at).map_or_else(|| group.add(), |i| first[sheet] + i);
            for c in Layer::within(g, lo, hi) {
                let a = g.center(c);
                let Some(i) = find(a).filter(|_| keep(a)) else {
                    continue;
                };
                group.join(node, first[sheet] + i);
                for side in &touching[sheet][i] {
                    let [x, y] = l.sides[*side].nodes;
                    let b = g.center(l.nodes[if x == i { y } else { x }]);
                    if keep(b) {
                        continue;
                    }
                    let (mut inside, mut outside) = (0.0, 1.0);
                    for _ in 0..10 {
                        let m = (inside + outside) / 2.0;
                        if keep(crate::toward(a, b, m)) {
                            inside = m
                        } else {
                            outside = m
                        }
                    }
                    ways.push((sheet, *side, (1.0 - inside).max(0.02)));
                }
            }
            node
        };
    let mut terminal: BTreeMap<(FootprintId, &str), Vec<usize>> = BTreeMap::new();
    let used: BTreeSet<_> = n
        .set
        .sources
        .iter()
        .chain(&n.set.loads)
        .map(|t| (t.footprint, t.pad.as_str()))
        .collect();
    for p in &n.pads {
        let key = (p.footprint, p.number);
        // Any other pad is just copper.
        if p.layers.is_some() && !used.contains(&key) {
            continue;
        }
        let Some((lo, hi)) = bounds(p.ring.iter()) else {
            continue;
        };
        let on = (0..layers.len()).filter(|i| p.on(layers[*i].id));
        let nodes: Vec<usize> = on
            .map(|i| spot(&mut group, i, p.at, lo, hi, &|q| in_ring(q, &p.ring)))
            .collect();
        for w in nodes.windows(2) {
            group.join(w[0], w[1]);
        }
        terminal.entry(key).or_default().extend(nodes.first());
    }
    let mut barrels = Vec::new();
    for (id, v) in
        n.b.vias
            .iter()
            .filter(|v| v.1.net.as_ref() == Some(&n.set.net))
    {
        let (d, t) = (
            v.drill.0 as f64 * 1e-9,
            (n.set.plating.0 as f64 * 1e-9).min(v.drill.0 as f64 * 5e-10),
        );
        let r = Pt::new(v.drill.0 / 2, v.drill.0 / 2);
        let cut = PI * t * (d - t);
        if cut <= 0.0 {
            return Err(format!(
                "A via of net {} has no hole or no copper in it",
                n.set.net.0
            ));
        }
        let mut last: Option<(usize, f64)> = None;
        for l in spans(&n.stack, v) {
            let z = n.stack.iter().find(|s| s.0 == l).map_or(0.0, |s| s.2);
            let Some(i) = rank(l) else { continue };
            let node = spot(&mut group, i, v.at, v.at - r, v.at + r, &|q| {
                dist(q, v.at) <= v.drill.0 as f64 / 2.0
            });
            if let Some((from, z0)) = last {
                barrels.push(Barrel {
                    via: *id,
                    ends: (from, node),
                    ohms: n.rho * (z - z0) * 1e-9 / cut,
                });
            }
            last = Some((node, z));
        }
    }
    for (sheet, side, way) in ways {
        let l = &mut layers[sheet];
        let s = &mut l.sides[side];
        // A side that is near two shapes keeps the shorter way.
        let [a, b] = s.nodes.map(|n| g.center(l.nodes[n]));
        s.gap = s.gap.min(way * dist(a, b));
    }
    // The resistors, by the groups they join.
    let mut links: Vec<(usize, usize, f64)> = Vec::new();
    for (k, l) in layers.iter().enumerate() {
        let sides = l.sides.iter().filter(|s| s.width > 0.0);
        links.extend(sides.map(|s| {
            (
                first[k] + s.nodes[0],
                first[k] + s.nodes[1],
                n.sheets[k].square * s.gap / s.width,
            )
        }));
    }
    let count = group.len();
    links.extend(barrels.iter().map(|b| (b.ends.0, b.ends.1, b.ohms)));
    let mut fed = Joined::new(count);
    for l in &mut links {
        (l.0, l.1) = (group.find(l.0), group.find(l.1));
        fed.join(l.0, l.1);
    }
    let mut deck = String::from("* DC drop\n");
    let mut live = BTreeSet::new();
    let mut taken: BTreeMap<usize, usize> = BTreeMap::new();
    let nodes = |group: &mut Joined, t: &cc_model::Terminal| -> Vec<usize> {
        let own = terminal.get(&(t.footprint, t.pad.as_str()));
        let mut v: Vec<usize> = own.into_iter().flatten().map(|i| group.find(*i)).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    // Per source the nodes it feeds, and how many sources feed each: pads that touch share a node.
    let mut feeds: Vec<Vec<usize>> = Vec::new();
    for (i, t) in n.set.sources.iter().enumerate() {
        let v = nodes(&mut group, t);
        for node in &v {
            if let Some(other) = taken.get(node) {
                let o = &n.set.sources[*other];
                if o.value != t.value {
                    let (a, b) = (name(t.footprint, &t.pad), name(o.footprint, &o.pad));
                    return Err(format!(
                        "Sources {a} and {b} touch each other but have different voltages"
                    ));
                }
                continue;
            }
            taken.insert(*node, i);
            live.insert(fed.find(*node));
            deck += &format!("V{node} n{node} 0 {:e}\n", t.value);
        }
        feeds.push(v);
    }
    let mut taps = Vec::new();
    for t in &n.set.loads {
        let v = nodes(&mut group, t);
        for node in &v {
            if !live.contains(&fed.find(*node)) {
                return Err(format!(
                    "Load {} has no copper connection to a source; route the net first",
                    name(t.footprint, &t.pad)
                ));
            }
            deck += &format!(
                "I{}_{node} n{node} 0 {:e}\n",
                taps.len() + 1,
                t.value / v.len() as f64
            );
        }
        taps.push(v);
    }
    let mut seen = BTreeSet::new();
    for (i, (a, b, ohms)) in links.iter().enumerate() {
        if a != b && live.contains(&fed.find(*a)) {
            deck += &format!("R{i} n{a} n{b} {ohms:e}\n");
            seen.extend([*a, *b]);
        }
    }
    deck += ".options klu\n.op\n.end\n";
    let run = cc_spice::run(&deck, cancel)?;
    let value = |k: String| {
        run.vectors
            .get(&k)
            .and_then(|v| v.first())
            .copied()
            .filter(|v| v.is_finite())
    };
    seen.extend(taken.keys());
    let mut volts = BTreeMap::new();
    for i in seen {
        let v = value(format!("v(n{i})")).ok_or("ngspice left out a part of the net")?;
        volts.insert(i, v);
    }
    let mut sources = Vec::new();
    for v in &feeds {
        let mut sum = 0.0;
        for node in v {
            let amps =
                value(format!("i(v{node})")).ok_or("ngspice left out the current of a source")?;
            sum -= amps / feeds.iter().filter(|f| f.contains(node)).count() as f64;
        }
        sources.push(sum);
    }
    let lowest = |v: &Vec<usize>, volts: &BTreeMap<usize, f64>| {
        v.iter()
            .filter_map(|i| volts.get(i))
            .copied()
            .fold(f64::INFINITY, f64::min)
    };
    Ok(Solved {
        loads: taps.iter().map(|v| lowest(v, &volts)).collect(),
        first,
        group: (0..count).map(|i| group.find(i)).collect(),
        volts,
        barrels,
        sources,
        layers,
    })
}

/// `name` gives a pad its name for messages, such as "U1.3".
pub fn check(
    b: &Board,
    set: &PowerNet,
    name: &dyn Fn(FootprintId, &str) -> String,
    cancel: &Cancel,
) -> Result<Report, String> {
    let n = Net::new(b, set, name)?;
    let (g, cell) = n.fine(cancel)?;
    let half = g.coarser();
    let rough = solve(&n, &half, n.layers(&half), name, cancel)?;
    let g = n.through_waists(&g, &half, &rough);
    let s = solve(&n, &g, n.layers(&g), name, cancel)?;
    let feed = set
        .sources
        .iter()
        .map(|t| t.value)
        .fold(f64::NEG_INFINITY, f64::max);
    let place = |t: &cc_model::Terminal| {
        let own = n
            .pads
            .iter()
            .find(|p| (p.footprint, p.number) == (t.footprint, &t.pad));
        own.map_or(Pt::default(), |p| p.at)
    };
    let mut loads: Vec<Load> = (set.loads.iter().zip(&s.loads).zip(&rough.loads))
        .map(|((t, v), v2)| Load {
            footprint: t.footprint,
            number: t.pad.clone(),
            pad: name(t.footprint, &t.pad),
            at: place(t),
            amps: t.value,
            volts: *v,
            drop: feed - v,
            error: (v - v2).abs(),
        })
        .collect();
    loads.sort_by(|a, b| b.drop.abs().total_cmp(&a.drop.abs()));
    let sources: Vec<Source> = (set.sources.iter().zip(&s.sources))
        .map(|(t, amps)| Source {
            pad: name(t.footprint, &t.pad),
            volts: t.value,
            amps: *amps,
        })
        .collect();
    let into: f64 = sources.iter().map(|s| s.volts * s.amps).sum();
    let out: f64 = loads.iter().map(|l| l.volts * l.amps).sum();
    let (mut tracks, necks, unmeasured) = currents(&n, &s, &g, cancel)?;
    let mut through: BTreeMap<ViaId, f64> = BTreeMap::new();
    for x in &s.barrels {
        let (Some(v), Some(w)) = (s.at(x.ends.0), s.at(x.ends.1)) else {
            continue;
        };
        let most = through.entry(x.via).or_default();
        *most = most.max((v - w).abs() / x.ohms);
    }
    let mut holes: Vec<Carrier> = through
        .into_iter()
        .filter_map(|(id, amps)| {
            let v = b.vias.get(&id)?;
            let t = set.plating.to_mm().min(v.drill.to_mm() / 2.0);
            Some(Carrier {
                item: Item::Via(id),
                at: v.at,
                layer: None,
                width: v.drill.to_mm(),
                amps,
                limit: limit(PI * t * (v.drill.to_mm() - t), set.rise),
            })
        })
        .collect();
    for v in [&mut tracks, &mut holes] {
        v.sort_by(|a, b| b.share().total_cmp(&a.share()));
    }
    Ok(Report {
        loads,
        sources,
        tracks,
        vias: holes,
        necks,
        unmeasured,
        watts: (into - out).max(0.0),
        cell: cell / 1e6,
        cells: s.volts.len(),
        map: map(&n, &s, &g),
    })
}

/// What each node carries across the lines of either axis: signed amperes per mm.
fn density(s: &Solved, k: usize, square: f64) -> Vec<[f64; 2]> {
    let l = &s.layers[k];
    // The two sides of a cell along an axis; a cell at the end of the copper has one.
    let mut sum = vec![[(0.0, 0.0); 2]; l.nodes.len()];
    for side in &l.sides {
        let Some(amps) = s.flow(k, square, side).filter(|_| side.width > 0.0) else {
            continue;
        };
        for n in side.nodes {
            let v = &mut sum[n][side.axis];
            (v.0, v.1) = (v.0 + amps, v.1 + side.width / 1e6);
        }
    }
    sum.into_iter()
        .map(|v| v.map(|(amps, width)| if width > 0.0 { amps / width } else { 0.0 }))
        .collect()
}
/// The width of copper that a line of the mesh cuts at a slant: the shorter cut at 45 degrees. A much shorter one is
/// not across the same strip.
fn across(polys: &[Poly], p: Pt, cut: f64) -> f64 {
    let rings = || {
        polys
            .iter()
            .flat_map(|p| std::iter::once(&p.outer).chain(&p.holes))
    };
    let slanted = [1.0, -1.0].map(|slope| {
        // Coordinates along and across a line of that slope through the point.
        let turn = |q: &Pt| {
            let (x, y) = ((q.x.0 - p.x.0) as f64, (q.y.0 - p.y.0) as f64);
            (x + slope * y, y - slope * x)
        };
        let mut ends = (f64::INFINITY, f64::INFINITY);
        for r in rings() {
            for (a, b) in r.iter().zip(r.iter().cycle().skip(1)) {
                let (a, b) = (turn(a), turn(b));
                if (a.1 > 0.0) != (b.1 > 0.0) {
                    let at = a.0 - a.1 * (b.0 - a.0) / (b.1 - a.1);
                    if at < 0.0 {
                        ends.0 = ends.0.min(-at)
                    } else {
                        ends.1 = ends.1.min(at)
                    }
                }
            }
        }
        (ends.0 + ends.1) / 2_f64.sqrt() / 1e6
    });
    slanted
        .into_iter()
        .filter(|w| *w > 0.7 * cut)
        .fold(cut, f64::min)
}
/// Current through tracks and through the narrow places of other copper: what crosses each cut of the mesh.
fn currents(
    n: &Net,
    s: &Solved,
    g: &Grid,
    cancel: &Cancel,
) -> Result<(Vec<Carrier>, Vec<Carrier>, usize), String> {
    let (mut out, mut necks, mut unmeasured) = (Vec::new(), Vec::new(), 0);
    for (k, sheet) in n.sheets.iter().enumerate() {
        stop(cancel)?;
        let l = &s.layers[k];
        let thickness = n
            .stack
            .iter()
            .find(|x| x.0 == sheet.layer)
            .map_or(0.0, |l| l.1.to_mm());
        let through: Vec<f64> = l
            .cuts
            .iter()
            .map(|c| {
                l.sides[c.sides.clone()]
                    .iter()
                    .filter_map(|x| s.flow(k, sheet.square, x))
                    .sum::<f64>()
                    .abs()
            })
            .collect();
        let mut known = vec![false; l.cuts.len()];
        let own = |t: &&(&TrackId, &cc_model::Track)| {
            t.1.layer == sheet.layer && t.1.net.as_ref() == Some(&n.set.net)
        };
        for (i, (id, t)) in n.b.tracks.iter().filter(|t| own(&t)).enumerate() {
            if i % 1000 == 0 {
                stop(cancel)?;
            }
            let path = flatten(&t.seg);
            let width = t.width.0 as f64;
            let mut most: Option<(f64, Pt)> = None;
            let mut alone = false;
            for w in path.windows(2) {
                let long = dist(w[0], w[1]).max(1.0);
                let slope = [
                    (w[1].x.0 - w[0].x.0) as f64 / long,
                    (w[1].y.0 - w[0].y.0) as f64 / long,
                ];
                for (share, axis, line, at) in g.crossings(w[0], w[1]) {
                    let Some(i) = l.cut(axis, line, at) else {
                        continue;
                    };
                    let c = &l.cuts[i];
                    // A line almost along the track says nothing about it; one of the other axis crosses it.
                    let steep = slope[axis].abs();
                    if steep < 0.3 || c.to - c.from > ALONE * width / steep {
                        continue;
                    }
                    (alone, known[i]) = (true, true);
                    if most.is_none_or(|m| through[i] > m.0) {
                        most = Some((through[i], crate::toward(w[0], w[1], share)));
                    }
                }
            }
            if let Some((amps, at)) = most.filter(|m| m.0 > 0.0) {
                out.push(Carrier {
                    item: Item::Track(*id),
                    at,
                    layer: Some(t.layer),
                    width: t.width.to_mm(),
                    amps,
                    limit: limit(t.width.to_mm() * thickness, n.set.rise),
                });
            } else if !alone
                && !n.inside(
                    k,
                    along(
                        &path,
                        path.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>() / 2.0,
                    ),
                )
            {
                unmeasured += 1;
            }
        }
        let mut all: Vec<Carrier> = Vec::new();
        for (c, amps) in l
            .cuts
            .iter()
            .zip(&through)
            .zip(&known)
            .filter(|x| !x.1 && *x.0.1 > 0.0)
            .map(|x| x.0)
        {
            let width = (c.to - c.from) / 1e6;
            let mut at = [((c.from + c.to) / 2.0) as i64; 2];
            at[c.axis] = g.line(c.axis, c.line) as i64;
            all.push(Carrier {
                item: Item::Net(n.set.net.clone()),
                at: Pt::new(at[0], at[1]),
                layer: Some(l.id),
                width,
                amps: *amps,
                limit: limit(width * thickness, n.set.rise),
            });
        }
        all.sort_by(|a, b| b.share().total_cmp(&a.share()));
        // Many lines cross one neck: the worst stands for those around it.
        let mut kept: Vec<Carrier> = Vec::new();
        for c in all {
            if kept.len() == NECKS {
                break;
            }
            if !kept
                .iter()
                .any(|o| dist(o.at, c.at) < 3e6 * o.width.max(1.0))
            {
                kept.push(c);
            }
        }
        for c in &mut kept {
            c.width = across(&sheet.polys, c.at, c.width);
            c.limit = limit(c.width * thickness, n.set.rise);
            if let Some(z) = n.zone(l.id, c.at) {
                c.item = Item::Zone(z);
            }
        }
        necks.extend(kept);
    }
    necks.sort_by(|a, b| b.share().total_cmp(&a.share()));
    necks.truncate(NECKS);
    Ok((out, necks, unmeasured))
}
fn map(n: &Net, s: &Solved, g: &Grid) -> Vec<Map> {
    let sheet = |(k, l): (usize, &Layer)| {
        let dense = density(s, k, n.sheets[k].square);
        let cells = l.nodes.iter().zip(&dense).enumerate();
        Map {
            layer: l.id,
            columns: g.lines[0].clone(),
            rows: g.lines[1].clone(),
            cells: cells
                .filter_map(|(i, (c, j))| Some((c.0, c.1, s.at(s.first[k] + i)?, j[0].hypot(j[1]))))
                .collect(),
        }
    };
    s.layers.iter().enumerate().map(sheet).collect()
}

/// A mesh error above this share of the drop is said.
const COARSE: f64 = 0.2;
/// What needs attention, worst first.
pub fn findings(r: &Report, set: &PowerNet) -> Vec<Finding> {
    let net = &set.net.0;
    let mut out = Vec::new();
    let mut add = |code: &str, severity, message, at, item| {
        out.push(Finding {
            code: code.into(),
            severity,
            message,
            at: Some(at),
            subjects: vec![item, Item::Net(set.net.clone())],
        });
    };
    for l in &r.loads {
        if let Some(most) = set.max_drop.filter(|m| l.drop.abs() > *m) {
            let m = format!(
                "{} loses {:.1} mV of {net}, {:.1} mV are allowed",
                l.pad,
                l.drop.abs() * 1e3,
                most * 1e3
            );
            add(
                "pi-drop",
                Severity::Error,
                m,
                l.at,
                Item::Pad(l.footprint, l.number.clone()),
            );
        }
    }
    let coarse = r.loads.iter().filter(|l| l.error > COARSE * l.drop.abs());
    if let Some(l) = coarse.max_by(|a, b| a.error.total_cmp(&b.error)) {
        let m = format!(
            "The mesh of {:.2} mm is coarse for this board: the drop at {} is {:.2} mV, give or take {:.2} mV",
            r.cell,
            l.pad,
            l.drop.abs() * 1e3,
            l.error * 1e3
        );
        add(
            "pi-mesh",
            Severity::Info,
            m,
            l.at,
            Item::Pad(l.footprint, l.number.clone()),
        );
    }
    let all = r.tracks.iter().chain(&r.vias).chain(&r.necks);
    for c in all.filter(|c| c.share() > 1.0) {
        let what = match c.layer {
            Some(_) if !matches!(c.item, Item::Track(_)) => {
                format!("A place {:.2} mm wide in the copper", c.width)
            }
            Some(_) => format!("A {:.2} mm track", c.width),
            None => format!("A via with a {:.2} mm hole", c.width),
        };
        let m = format!(
            "{what} of {net} carries {:.2} A; {:.2} A warm it by {} °C (IPC-2152 fit)",
            c.amps, c.limit, set.rise
        );
        add("pi-current", Severity::Warning, m, c.at, c.item.clone());
    }
    out
}
