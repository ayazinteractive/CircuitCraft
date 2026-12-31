//! What IPC-2581, ODB++ and IPC-D-356A have in common: names, layers, parts, holes and the closed board edge.
use crate::common::{bounds, centre, outline};
use crate::features::{Hole, holes, pad_net, sides};
use crate::layers::TECHNICAL;
use crate::{Art, bom, is_fitted, not_fitted};
use cc_geom::{cross, dist, in_ring, place};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Millimetres without trailing zeros.
pub(crate) fn mm(v: Nm) -> String {
    let s = crate::mm(v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}
/// The y axis of the files points up.
pub(crate) fn up(p: Pt) -> (String, String) {
    (mm(p.x), mm(Nm(0) - p.y))
}
pub(crate) fn degrees(a: Angle) -> String {
    let a = i64::from(a.0.rem_euclid(360_000));
    mm(Nm(a * 1000))
}
/// UTC as (year, month, day, hour, minute, second).
pub fn now() -> [u64; 6] {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    date(since.map_or(0, |d| d.as_secs()))
}
fn date(seconds: u64) -> [u64; 6] {
    let (mut days, s) = (seconds / 86_400, seconds % 86_400);
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let mut month = 1;
    for n in [
        31,
        28 + u64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
    ] {
        if days < n {
            break;
        }
        days -= n;
        month += 1;
    }
    [year, month, days + 1, s / 3600, s / 60 % 60, s % 60]
}

/// Gives out names that a format allows, each only once whatever its case.
#[derive(Default)]
pub(crate) struct Names(HashSet<String>);
impl Names {
    pub fn add(&mut self, wanted: &str, max: usize, allowed: impl Fn(char) -> bool) -> String {
        let clean = |c: char| if allowed(c) { c } else { '_' };
        let clean: String = wanted.trim().chars().map(clean).collect();
        let mut name: String = clean.chars().take(max).collect();
        let mut n = 1;
        while name.is_empty() || !self.0.insert(name.to_lowercase()) {
            n += 1;
            let tail = n.to_string();
            name = clean
                .chars()
                .take(max.saturating_sub(tail.len() + 1))
                .collect();
            name = format!("{name}_{tail}");
        }
        name
    }
}
impl Names {
    /// The name of a layer, step or job: ODB++ allows no dot or sign at its ends.
    pub fn entity(&mut self, wanted: &str, max: usize) -> String {
        let short: String = wanted.trim().chars().take(max).collect();
        let short = short.trim_matches(['.', '-', '+']);
        // They are folders in ODB++.
        let mark = if reserved(short) { "_" } else { "" };
        self.add(&format!("{mark}{short}"), max, plain)
    }
}
/// Windows keeps these names for devices, whatever the case and the extension.
pub fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let low = stem.to_lowercase();
    let port = |p: &str| {
        let n = low.strip_prefix(p);
        n.is_some_and(|n| {
            n.chars().count() == 1 && n.contains(|c| "123456789\u{b9}\u{b2}\u{b3}".contains(c))
        })
    };
    ["con", "prn", "aux", "nul"].contains(&low.as_str()) || port("com") || port("lpt")
}
pub(crate) fn plain(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-_.+".contains(c)
}

pub(crate) struct Level {
    /// `None` for a dielectric.
    pub id: Option<LayerId>,
    pub name: String,
    pub kind: LayerKind,
    /// -1 top, 1 bottom, 0 inside or both.
    pub side: i8,
    pub thickness: Nm,
    pub epsilon: Option<f64>,
}
impl Level {
    pub fn prepreg(&self) -> bool {
        self.name.to_lowercase().contains("prepreg")
    }
}
pub(crate) struct Component<'a> {
    pub id: FootprintId,
    pub placed: &'a Placed,
    pub name: String,
    /// Index in `Job::packages`.
    pub package: usize,
    /// Index in `Job::items`.
    pub item: usize,
    pub fitted: bool,
}
pub(crate) struct Package<'a> {
    pub name: String,
    pub footprint: &'a Footprint,
    /// One name for each pad, all different.
    pub pins: Vec<String>,
    pub through: bool,
}
/// A line of the parts list: what is bought.
pub(crate) struct Purchase {
    pub name: String,
    /// Title and content of the columns that are filled in.
    pub cells: Vec<(String, String)>,
}
impl Purchase {
    pub fn cell(&self, title: &str) -> &str {
        let hit = self.cells.iter().find(|c| c.0 == title);
        hit.map_or("", |c| c.1.as_str())
    }
}
pub(crate) struct Job<'a> {
    pub art: Art<'a>,
    pub absent: BTreeSet<SymbolId>,
    /// From the top to the bottom, then the layers that are not part of the stack.
    pub layers: Vec<Level>,
    pub packages: Vec<Package<'a>>,
    pub components: Vec<Component<'a>>,
    pub items: Vec<Purchase>,
    pub holes: Vec<Hole<'a>>,
    /// Drill layers: name, plated, first and last copper layer.
    pub drills: Vec<(String, bool, usize, usize)>,
    pub nets: Vec<&'a str>,
    /// The board edge, then the cutouts.
    pub edge: Vec<Vec<Seg>>,
    /// The layer of the V-score lines, if a panel has some.
    pub score: Option<String>,
}
/// What a panel adds to the copies of the board: its rails and how it is cut.
pub(crate) struct Frame<'a> {
    /// Fiducials, text and holes of the rails; the edge is what is left after routing.
    pub art: Art<'a>,
    /// The edge of the panel, then what is routed away inside.
    pub edge: Vec<Vec<Seg>>,
    pub score: &'a [(Pt, Pt)],
    /// Where the origin of each copy lies, and its angle.
    pub copies: Vec<(Pt, Angle)>,
}
/// A mounting hole: nothing to buy, place or connect.
pub fn bare(f: &Placed) -> bool {
    f.symbol.is_none() && f.nets.is_empty() && f.footprint.pads.iter().all(|q| q.drill.is_some())
}
fn levels(art: &Art, names: &mut Names) -> Vec<Level> {
    let b = art.b;
    let own = |id: LayerId| b.layers.iter().find(|l| l.id == id);
    let mut level = |id: LayerId, kind: LayerKind, side: i8| {
        let usual = TECHNICAL.iter().find(|t| t.0 == id).map(|t| t.1);
        let l = own(id);
        let name = l.map(|l| l.name.clone());
        let name = name
            .or(usual.map(str::to_owned))
            .unwrap_or(format!("Layer {}", id.0));
        Level {
            id: (kind != LayerKind::Dielectric).then_some(id),
            name: names.entity(&name, 40),
            kind,
            side,
            thickness: l.map_or(Nm(0), |l| l.thickness),
            epsilon: l.and_then(|l| l.epsilon_r),
        }
    };
    let mut out = vec![
        level(F_PASTE, LayerKind::Paste, -1),
        level(F_SILK, LayerKind::Silk, -1),
        level(F_MASK, LayerKind::Mask, -1),
    ];
    // `board.stackup` keeps the list in stack order; inner layers that do not follow it still go inside.
    let mut stack: Vec<&Layer> = b
        .layers
        .iter()
        .filter(|l| matches!(l.kind, LayerKind::Copper | LayerKind::Dielectric))
        .collect();
    let listed: Vec<LayerId> = stack
        .iter()
        .filter(|l| l.kind == LayerKind::Copper)
        .map(|l| l.id)
        .collect();
    if listed != art.copper {
        stack.sort_by_key(|l| match l.kind {
            LayerKind::Copper => (art.copper.last() == Some(&l.id), l.id),
            _ => (false, LayerId(u16::MAX)),
        });
        stack.dedup_by_key(|l| (l.kind == LayerKind::Copper, l.id));
    }
    for l in stack {
        let last = art.copper.last() == Some(&l.id);
        let side = match l.kind {
            LayerKind::Copper if art.copper.first() == Some(&l.id) => -1,
            LayerKind::Copper if last => 1,
            _ => 0,
        };
        out.push(level(l.id, l.kind, side));
    }
    out.extend([
        level(B_MASK, LayerKind::Mask, 1),
        level(B_SILK, LayerKind::Silk, 1),
        level(B_PASTE, LayerKind::Paste, 1),
        level(EDGE, LayerKind::Edge, 0),
    ]);
    let known: Vec<LayerId> = out.iter().filter_map(|l| l.id).collect();
    let others: BTreeSet<LayerId> = art.drawings.iter().map(|d| d.layer).collect();
    for id in others.into_iter().filter(|l| !known.contains(l)) {
        out.push(match id.0 {
            49 => level(id, LayerKind::Fab, -1),
            48 => level(id, LayerKind::Fab, 1),
            47 => level(id, LayerKind::Courtyard, -1),
            46 => level(id, LayerKind::Courtyard, 1),
            _ => level(id, LayerKind::User, 0),
        });
    }
    out
}
/// The board as `art` has it, with the layers that the frame needs as well.
pub(crate) fn job_of<'a>(
    p: &'a Project,
    art: Art<'a>,
    frame: Option<&Frame>,
) -> Result<Job<'a>, String> {
    let b = art.b;
    let absent = not_fitted(p);
    let table = bom(p, &[])?;
    let (mut refs, mut goods, mut kinds) = (Names::default(), Names::default(), Names::default());
    let mut lines: BTreeMap<&str, usize> = BTreeMap::new();
    let mut found: BTreeMap<(Option<usize>, usize), usize> = BTreeMap::new();
    for (i, l) in table.lines.iter().enumerate() {
        lines.extend(l.designators.iter().map(|d| (d.as_str(), i)));
    }
    let mut same: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let (mut packages, mut components, mut items) = (Vec::<Package>::new(), vec![], vec![]);
    for (id, f) in b.footprints.iter().filter(|(_, f)| !bare(f)) {
        let known = same.entry(&f.footprint.name).or_default();
        let hit = known
            .iter()
            .find(|i| *packages[**i].footprint == f.footprint);
        let package = hit.copied().unwrap_or(packages.len());
        if package == packages.len() {
            known.push(package);
            let mut pins = Names::default();
            let pads = f.footprint.pads.iter();
            packages.push(Package {
                name: kinds.add(&f.footprint.name, 64, plain),
                footprint: &f.footprint,
                pins: pads
                    .map(|q| match (q.number.trim(), &q.drill) {
                        ("", Some(d)) if !d.plated => pins.add("NPTH", 32, plain),
                        ("", _) => pins.add("PAD", 32, plain),
                        (n, _) => pins.add(n, 32, plain),
                    })
                    .collect(),
                through: f.footprint.pads.iter().any(|q| q.drill.is_some()),
            });
        }
        let line = f.symbol.and(lines.get(f.designator.as_str()).copied());
        // Without a schematic the footprint is all that is known.
        let key = (line, if line.is_some() { 0 } else { package });
        let item = *found.entry(key).or_insert_with(|| {
            let cells: Vec<(String, String)> = match line.and_then(|i| table.lines.get(i)) {
                Some(l) => table.columns.iter().cloned().zip(l.cells.clone()).collect(),
                None => vec![("Footprint".into(), f.footprint.name.clone())],
            };
            let cells = cells.into_iter().filter(|c| !c.1.is_empty()).collect();
            let mut new = Purchase {
                name: String::new(),
                cells,
            };
            let name = match new.cell("Part number") {
                "" => format!("{} {}", new.cell("Value"), new.cell("Footprint")),
                n => n.to_owned(),
            };
            new.name = goods.add(&name, 64, plain);
            items.push(new);
            items.len() - 1
        });
        components.push(Component {
            id: *id,
            placed: f,
            name: refs.add(&f.designator, 32, plain),
            package,
            item,
            fitted: is_fitted(f, &absent),
        });
    }
    let mut names = Names::default();
    // ODB++ keeps these two for the parts.
    for name in ["comp_+_top", "comp_+_bot"] {
        names.add(name, 40, plain);
    }
    let layers = levels(&art, &mut names);
    let lines = frame.filter(|f| !f.score.is_empty());
    let score = lines.map(|_| names.entity("V-score", 40));
    let drill = |(bare, a, b): (bool, usize, usize)| {
        let kind = if bare { "NPTH" } else { "PTH" };
        let name = format!("Drill_{kind}_{}-{}", a + 1, b + 1);
        (names.add(&name, 40, plain), !bare, a, b)
    };
    let holes = holes(b, &art.copper)?;
    let more = match frame {
        Some(f) => crate::features::holes(f.art.b, &art.copper)?,
        None => Vec::new(),
    };
    let drills = holes.iter().chain(&more);
    let drills: BTreeSet<_> = drills.map(|h| (!h.plated, h.from, h.to)).collect();
    let on_pads = b
        .footprints
        .values()
        .flat_map(|f| f.footprint.pads.iter().filter_map(|q| pad_net(f, q)));
    let on_copper = b.tracks.values().map(|t| &t.net);
    let on_copper = on_copper
        .chain(b.vias.values().map(|v| &v.net))
        .chain(b.zones.values().filter(|z| !z.keepout).map(|z| &z.net))
        .flatten()
        .map(|n| n.0.as_str())
        .filter(|n| !n.is_empty());
    let nets: BTreeSet<&str> = on_pads.chain(on_copper).collect();
    Ok(Job {
        edge: rings(&art.edges)?,
        layers,
        packages,
        components,
        items,
        drills: drills.into_iter().map(drill).collect(),
        holes,
        nets: nets.into_iter().collect(),
        absent,
        art,
        score,
    })
}
/// Corners of the box around the pads and the drawings of a footprint, in its own coordinates.
pub(crate) fn body(f: &Footprint) -> (Pt, Pt) {
    let mut all: Vec<Pt> = Vec::new();
    for d in &f.drawings {
        if !matches!(d.kind, DrawingKind::Text { .. }) {
            all.extend(crate::common::trace(&d.kind).into_iter().flatten());
        }
    }
    for q in &f.pads {
        all.extend(outline(q).into_iter().map(|p| place(p, q.at, q.rot, false)));
    }
    bounds(all.iter()).unwrap_or_default()
}

fn ends(s: &Seg) -> (Pt, Pt) {
    let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = s;
    (*a, *b)
}
/// Puts the pieces of the board edge in order: the outer edge first, then the cutouts, all counterclockwise as seen.
pub(crate) fn rings(edges: &[Drawing]) -> Result<Vec<Vec<Seg>>, String> {
    /// Two ends this close are one corner.
    const NEAR: f64 = 10_000.0;
    let mut out: Vec<Vec<Seg>> = Vec::new();
    let mut open: Vec<Seg> = Vec::new();
    for d in edges {
        match &d.kind {
            DrawingKind::Seg(s) => open.push(s.clone()),
            DrawingKind::Circle { c, r } => out.push(crate::features::halves(*c, *r).into()),
            DrawingKind::Poly(q) => {
                let all = std::iter::once(&q.outer).chain(&q.holes);
                out.extend(all.map(|r| sides(r).collect()));
            }
            DrawingKind::Text { .. } => {}
        }
    }
    // shortcut: compares every piece with every other, needs an index for edges of many thousand pieces
    while let Some(first) = open.pop() {
        let (start, mut at) = ends(&first);
        let mut ring = vec![first];
        while ring.len() < 2 && dist(start, at) > 0.0 || dist(start, at) > NEAR {
            let near = |s: &Seg| {
                let (a, b) = ends(s);
                dist(a, at).min(dist(b, at))
            };
            let next = open.iter().enumerate().map(|(i, s)| (i, near(s)));
            let next = next.min_by(|a, b| a.1.total_cmp(&b.1));
            let Some((i, _)) = next.filter(|n| n.1 <= NEAR) else {
                return Err(format!(
                    "the board edge is not closed near {} mm, {} mm",
                    mm(at.x),
                    mm(at.y)
                ));
            };
            let s = open.swap_remove(i);
            let (a, b) = ends(&s);
            let back = dist(b, at) < dist(a, at);
            let end = if back { a } else { b };
            ring.push(match s {
                Seg::Line { .. } => Seg::Line { a: at, b: end },
                Seg::Arc { mid, .. } => Seg::Arc { a: at, mid, b: end },
            });
            at = end;
        }
        if let Some(Seg::Line { b, .. } | Seg::Arc { b, .. }) = ring.last_mut() {
            *b = start;
        }
        out.push(ring);
    }
    let path = |r: &[Seg]| -> Vec<Pt> {
        r.iter()
            .flat_map(|s| crate::common::trace(&DrawingKind::Seg(s.clone())))
            .flatten()
            .collect()
    };
    let size = |r: &[Pt]| -> i128 {
        let o = r.first().copied().unwrap_or_default();
        r.windows(2).map(|w| cross(o, w[0], w[1])).sum()
    };
    let mut all: Vec<(Vec<Seg>, Vec<Pt>, i128)> = out
        .into_iter()
        .map(|r| {
            let p = path(&r);
            let n = size(&p);
            (r, p, n)
        })
        .filter(|r| r.2 != 0)
        .collect();
    all.sort_by_key(|r| std::cmp::Reverse(r.2.abs()));
    let Some((_, outer, _)) = all.first() else {
        return Err("the board edge encloses no area".into());
    };
    if let Some((_, r, _)) = all.iter().skip(1).find(|r| !in_ring(r.1[0], outer)) {
        return Err(format!(
            "there is more than one board: a second edge is near {} mm, {} mm",
            mm(r[0].x),
            mm(r[0].y)
        ));
    }
    let turn = |(mut r, _, n): (Vec<Seg>, Vec<Pt>, i128)| {
        // With y pointing down a positive area runs clockwise as seen.
        if n > 0 {
            r.reverse();
            for s in &mut r {
                let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = s;
                std::mem::swap(a, b);
            }
        }
        r
    };
    Ok(all.into_iter().map(turn).collect())
}
/// Centre of an arc and whether it runs clockwise as seen; `None` for a line.
pub(crate) fn bend(s: &Seg) -> Option<(Pt, bool)> {
    match s {
        Seg::Line { .. } => None,
        Seg::Arc { a, mid, b } => centre(*a, *mid, *b).map(|c| (c, cross(*a, *mid, *b) > 0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_names() {
        assert_eq!(date(0), [1970, 1, 1, 0, 0, 0]);
        assert_eq!(date(951_782_400 + 3_661), [2000, 2, 29, 1, 1, 1]);
        assert_eq!(date(1_798_761_599), [2026, 12, 31, 23, 59, 59]);
        let mut n = Names::default();
        let mut add = |s| n.add(s, 6, plain);
        assert_eq!(add("GND/A"), "GND_A");
        assert_eq!(add("gnd a"), "gnd__2");
        assert_eq!(add("gnd,a"), "gnd__3");
        assert_eq!((add(""), add("ü")), ("_2".into(), "_".into()));
    }
    #[test]
    fn device_names_are_changed() {
        for n in ["CON", "aux", "Nul.gbr", "com1", "LPT9.a.b", "prn .x"] {
            assert!(reserved(n), "{n}");
        }
        for n in [
            "",
            "CONN",
            "com",
            "com0",
            "com10",
            "auxiliary",
            "a.con",
            "_CON",
        ] {
            assert!(!reserved(n), "{n}");
        }
        let mut n = Names::default();
        assert_eq!(n.entity("Aux", 40), "_Aux");
        assert_eq!(n.entity("con.1", 40), "_con.1");
    }
    #[test]
    fn the_edge_is_put_in_order() {
        let p = |x: f64, y: f64| Pt::mm(x, y);
        let line = |a, b| Drawing {
            layer: EDGE,
            width: Nm(0),
            kind: DrawingKind::Seg(Seg::Line { a, b }),
        };
        let circle = |x| Drawing {
            kind: DrawingKind::Circle {
                c: p(x, 5.0),
                r: Nm::mm(1.0),
            },
            ..line(p(0.0, 0.0), p(0.0, 0.0))
        };
        // Any order and direction, with a gap of 5 um in one corner.
        let mut e = vec![
            circle(5.0),
            line(p(0.0, 0.0), p(10.0, 0.0)),
            line(p(0.0, 10.0), p(10.0, 10.0)),
            line(p(10.0, 0.005), p(10.0, 10.0)),
            line(p(0.0, 10.0), p(0.0, 0.0)),
        ];
        let r = rings(&e).unwrap();
        assert_eq!((r.len(), r[0].len(), r[1].len()), (2, 4, 2));
        for r in &r {
            for (s, t) in r.iter().zip(r.iter().cycle().skip(1)) {
                assert_eq!(ends(s).1, ends(t).0);
            }
        }
        e[0] = circle(50.0);
        assert!(rings(&e).unwrap_err().contains("more than one board"));
        e.remove(1);
        assert!(rings(&e).unwrap_err().contains("not closed"));
        assert!(rings(&[]).is_err());
    }
}
