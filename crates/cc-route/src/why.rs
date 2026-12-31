//! Why a pin stays open: the cheapest way through everything on the board shows what is in the way.
use super::*;

/// "0.1 mm", without needless zeros.
fn mm(v: f64) -> String {
    format!("{} mm", (v / 100.0).round() / 1e4)
}
/// A shape near a place: what it is, how close it is, and how close it may be.
struct Near<'a> {
    shape: &'a Shape,
    away: f64,
    need: f64,
}
impl Near<'_> {
    fn slack(&self) -> f64 {
        self.away - self.need
    }
}
fn by_slack(a: &Near, b: &Near) -> std::cmp::Ordering {
    a.slack().total_cmp(&b.slack())
}
/// Pads (place and layers) that hang together but not on the rest of their net.
pub(crate) type Island = Vec<(Pt, Vec<usize>)>;
/// Groups of pads of the net that are not joined to the largest one. If nothing is joined, that is every pad.
pub(crate) fn islands(shapes: &[Shape], fills: &[Fill], net: &NetName) -> Vec<Island> {
    let (own, group, _) = groups(shapes, fills, net);
    let mut all: BTreeMap<usize, Island> = BTreeMap::new();
    for (s, g) in own.iter().zip(&group).filter(|x| x.0.goal) {
        let at = s.anchors.iter().map(|a| (*a, s.layers.clone()));
        all.entry(*g).or_default().extend(at);
    }
    // A pour counts as one more pad.
    let size = |g: &usize| all[g].len() + usize::from(group[own.len()..].contains(g));
    let main = all.keys().copied().max_by_key(|g| (size(g), Reverse(*g)));
    if let Some(main) = main.filter(|g| all.len() < 2 || size(g) > 1) {
        all.remove(&main);
    }
    all.into_values().collect()
}

impl Router<'_, '_> {
    /// The place of each open pad with the reason. Call it after `run`.
    pub fn explain(&self, names: &BTreeMap<Pt, String>) -> BTreeMap<(NetName, Pt), String> {
        let bad = |x: &usize| self.nets[*x].wire.as_ref().is_none_or(|w| w.missing > 0);
        let bad: Vec<usize> = (0..self.nets.len()).filter(bad).collect();
        let mut out = BTreeMap::new();
        if bad.is_empty() || self.cancel.is_cancelled() {
            return out;
        }
        let fills = self.fills_now();
        let mut jobs: Vec<(usize, Island, Vec<Island>)> = Vec::new();
        for x in bad {
            let net = &self.nets[x];
            let mut shapes: Vec<Shape> = (self.fixed.iter())
                .filter(|s| s.net.as_ref() == Some(net.name))
                .cloned()
                .collect();
            let wires = net.wire.iter().flat_map(|w| wire_shapes(w, &self.g.cu));
            shapes.extend(wires);
            let open = islands(&shapes, &fills, net.name);
            let pads = |keep: &dyn Fn(Pt) -> bool| -> Island {
                let pads = shapes.iter().filter(|s| s.goal);
                let at = pads.flat_map(|s| s.anchors.iter().map(|a| (*a, s.layers.clone())));
                at.filter(|a| keep(a.0)).collect()
            };
            for one in &open {
                let rest = pads(&|p| !one.iter().any(|q| q.0 == p));
                jobs.push((x, one.clone(), vec![rest]));
            }
        }
        let mut pool = self.pool();
        let why = each(&mut pool, jobs.len(), |k, s| {
            let (x, from, to) = &jobs[k];
            self.why(*x, from, &to[0], names, s)
        });
        for ((x, pads, _), why) in jobs.into_iter().zip(why) {
            let why = why.unwrap_or_default();
            let net = self.nets[x].name;
            out.extend((pads.into_iter()).map(|p| ((net.clone(), p.0), why.clone())));
        }
        out
    }
    fn why(
        &self,
        x: usize,
        from: &Island,
        to: &Island,
        names: &BTreeMap<Pt, String>,
        s: &mut Scratch,
    ) -> String {
        if self.cancel.is_cancelled() {
            return "cancelled".into();
        }
        let (g, n, id) = (self.g, self.g.plane(), x as u16 + 1);
        let net = &self.nets[x];
        let part = |pads: &Island| {
            let at = |(p, on): &(Pt, Vec<usize>)| {
                let (i, p) = (g.near(p.x.0, p.y.0), *p);
                let on = on.clone().into_iter();
                on.map(move |l| ((l * n + i) as u32, p, 0, ANY))
            };
            Part {
                nodes: pads.iter().flat_map(at).collect(),
                ..Default::default()
            }
        };
        let parts = [part(from), part(to)];
        self.begin(x, s);
        let Some(path) = self.path(x, &parts, 0, s, THROUGH) else {
            return "the board edge lies between it and the rest of its net".into();
        };
        let price = |j: u32| {
            let j = j as usize;
            self.enter(net, id, j, &s.at[j], s.net, THROUGH)
                .map_or(WALL, |e| e.0)
        };
        let run: Vec<u32> = (path.iter().copied())
            .skip_while(|j| price(*j) < WALL)
            .take_while(|j| price(*j) == WALL)
            .collect();
        if !run.is_empty() {
            let track = self.tight(x, &run, names);
            let via = self.no_via(x, from, names, s);
            return [Some(track), via]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("; ");
        }
        let all = self.history.len() as u32;
        let steps = path
            .windows(2)
            .filter(|w| w[0] as usize / n != w[1] as usize / n);
        let mut places: BTreeSet<u32> = steps.map(|w| all + w[1] % n as u32).collect();
        places.extend(path.iter().filter(|j| price(**j) == RIVAL));
        let near = |o: &&Net| {
            let marks = o.wire.iter().flat_map(|w| &w.marks[net.class]);
            let on = |m: &(u32, u8)| m.1 & (VIA_BIT | 3) != 0 && places.contains(&m.0);
            o.name != net.name && marks.into_iter().any(on)
        };
        let rivals = self.nets.iter().filter(near).map(|o| o.name.0.as_str());
        let rivals: Vec<&str> = rivals.take(4).collect();
        if rivals.is_empty() {
            return "no path found that keeps the hole spacing between its vias, or its tracks would cut a pour".into();
        }
        let rivals = rivals.join(", ");
        format!("no room left: the only way crosses the tracks of {rivals}")
    }
    /// Fixed shapes around a node, seen by a track (`via` false) or a via of the net.
    fn around(&self, x: usize, i: usize, layer: Option<usize>, half: f64) -> Vec<Near<'_>> {
        let c = &self.classes[self.nets[x].class];
        let p = self.g.pt(i);
        let drill = c.rules.via[self.g.ctx[i]].1.0 as f64 / 2.0;
        let r = half.max(drill) + c.needs.iter().map(|n| most(n)).fold(HOLE_GAP, f64::max);
        let (px, py) = (p.x.0 as f64, p.y.0 as f64);
        let near = AABB::from_corners([px - r, py - r], [px + r, py + r]);
        let found = self.index.locate_in_envelope_intersecting(&near);
        let mut out: Vec<Near> = found
            .filter_map(|e| {
                let shape = &self.fixed[e.data];
                let own = shape.net.as_ref() == Some(self.nets[x].name);
                let need = match (layer, shape.kind) {
                    (Some(l), _) if own || !shape.layers.contains(&l) => return None,
                    (None, Kind::Hole) => HOLE_GAP + drill,
                    // A via beside its own pad only has to leave the pad free.
                    (None, _) if own && !shape.pad => return None,
                    (None, _) if own => half,
                    _ => c.need(self.g, i, shape, self.tables[e.data]) + half,
                };
                let away = shape.dist_seg(p, p);
                Some(Near { shape, away, need })
            })
            .collect();
        out.sort_by(by_slack);
        out
    }
    fn name(&self, s: &Shape, names: &BTreeMap<Pt, String>) -> String {
        let pin = s
            .anchors
            .iter()
            .filter(|_| s.pad)
            .find_map(|a| names.get(a));
        match (s.kind, pin, &s.net) {
            (Kind::Keepout, ..) => "a keepout".into(),
            (Kind::Hole, ..) => "a hole".into(),
            (_, Some(pin), _) => pin.clone(),
            (_, _, Some(net)) => format!("the copper of {}", net.0),
            _ => "the board edge or copper without a net".into(),
        }
    }
    /// What a track does not fit through at the blocked nodes.
    fn tight(&self, x: usize, run: &[u32], names: &BTreeMap<Pt, String>) -> String {
        let net = &self.nets[x];
        let rules = &self.classes[net.class].rules;
        let n = self.g.plane();
        let mut worst: Option<(f64, usize, f64, Vec<Near>)> = None;
        for &j in run {
            let (l, i) = (j as usize / n, j as usize % n);
            let neck = self.fine[i] || net.necks.iter().any(|n| dist(n.0, self.g.pt(i)) < n.1);
            let half = if neck { &rules.neck } else { &rules.half }[self.g.ctx[i]];
            let near = self.around(x, i, Some(l), half);
            let Some(first) = near.first().map(Near::slack) else {
                continue;
            };
            if worst.as_ref().is_none_or(|w| first < w.0) {
                worst = Some((first, i, half, near));
            }
        }
        let Some((_, i, half, near)) = worst else {
            return "the clearance rules leave no way out".into();
        };
        let (a, wide) = (&near[0], mm(2.0 * half));
        let gap = |b: &Near| {
            let d = a.shape.edges().map(|(p, q)| b.shape.dist_seg(p, q));
            (d.fold(f64::MAX, f64::min) - a.shape.r).max(0.0)
        };
        let clear = |s: &Near| s.need - half;
        let pairs = near[1..].iter().map(|b| (gap(b), b));
        let pair = pairs.min_by(|p, q| {
            let left = |v: &(f64, &Near)| v.0 - v.1.need;
            left(p).total_cmp(&left(q))
        });
        let one = self.name(a.shape, names);
        if let Some((gap, b)) = pair {
            let need = clear(a) + clear(b) + 2.0 * half;
            let rule = if clear(a) == clear(b) {
                mm(clear(a))
            } else {
                format!("{} and {}", mm(clear(a)), mm(clear(b)))
            };
            let two = self.name(b.shape, names);
            if gap < need {
                return format!(
                    "a {wide} track with {rule} clearance needs {}, but {one} and {two} are {} apart",
                    mm(need),
                    mm(gap)
                );
            }
            if gap < need + 2.0 * self.g.cell as f64 {
                return format!(
                    "a {wide} track with {rule} clearance needs {} of the {} between {one} and {two}: it only fits beside the {} routing grid",
                    mm(need),
                    mm(gap),
                    mm(self.g.cell as f64)
                );
            }
        }
        let layer = self.g.pt(i);
        format!(
            "{one} is in the way at {}, {} mm: a {wide} track must stay {} away",
            layer.x.to_mm(),
            layer.y.to_mm(),
            mm(clear(a))
        )
    }
    /// The best place for a via that the pads can reach, if none is good enough.
    fn no_via(
        &self,
        x: usize,
        from: &Island,
        names: &BTreeMap<Pt, String>,
        s: &Scratch,
    ) -> Option<String> {
        let (g, n) = (self.g, self.g.plane());
        if g.cu.len() < 2 || from.iter().any(|p| p.1.len() == g.cu.len()) {
            return None;
        }
        let class = &self.classes[self.nets[x].class];
        let mut best: Option<(f64, usize, Near)> = None;
        for (p, on) in from {
            for i in g.window(*p, *p, 3e6) {
                let reached = |l: &usize| {
                    let v = &s.at[l * n + i];
                    v.seen == s.search && v.cost < WALL
                };
                if !on.iter().any(reached) {
                    continue;
                }
                if [FREE, x as u16 + 1].contains(&class.spots[i].0) {
                    return None;
                }
                let half = class.rules.via[g.ctx[i]].0.0 as f64 / 2.0;
                let Some(worst) = self.around(x, i, None, half).into_iter().next() else {
                    continue;
                };
                if best.as_ref().is_none_or(|b| worst.slack() > b.0) {
                    best = Some((worst.slack(), i, worst));
                }
            }
        }
        let (_, i, near) = best?;
        let (size, drill) = class.rules.via[g.ctx[i]];
        Some(format!(
            "no via fits beside the pad: a {}/{} via must stay {} (center) from {}, the best place has {}",
            mm(size.0 as f64),
            mm(drill.0 as f64),
            mm(near.need),
            self.name(near.shape, names),
            mm(near.away)
        ))
    }
}
