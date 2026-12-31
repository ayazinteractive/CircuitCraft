//! Several copies of the board on one panel: where they lie, how they are held and cut apart, and the panel's files.
//! The panel has its lower left corner at 0, 0; the y axis of the model points down, so the panel lies above it.
use crate::bom::not_fitted;
use crate::common::{bounds, outline};
use crate::features::{Owner, Shape, features, holes, on_board};
use crate::handoff::rings;
use crate::layers::{body, corners, length};
use crate::sheet::{info, title};
use crate::{Art, art};
mod files;
mod trim;
use cc_geom::{dist_seg_seg, in_ring, ops, place, segments_touch};
use cc_model::*;
pub use files::{panel_board, panel_files};
use std::collections::{BTreeMap, BTreeSet};

const MM: i64 = 1_000_000;
const MAX_BOARDS: u32 = 400;
/// The usual production format; a panel without a limit of its own is measured against it.
const FAB_MAX: Pt = Pt::new(500 * MM, 400 * MM);
/// The narrowest slot that is routed everywhere.
const ROUTER: Nm = Nm(MM);
/// Copper from the line of a V-score: closer than the first is cut, closer than the second is at risk.
const SCORE_COPPER: (f64, f64) = (0.2e6, 0.4e6);
const BITE_COPPER: (f64, f64) = (0.1e6, 0.2e6);
/// Board between a hole or a cut-out and where the board is separated: less than the first breaks out.
const WEB: (f64, f64) = (0.5e6, 1e6);
/// Parts closer than this to where the board is broken can crack.
const PART: f64 = 1e6;
/// Board that is left around a tooling hole.
const HOLE_EDGE: Nm = Nm(MM);
const FIDUCIAL: Nm = Nm(500_000);
const FIDUCIAL_MASK: Nm = Nm(MM);
/// From the end of the rail to the first tooling hole.
const FROM_END: Nm = Nm(5 * MM);
const SIDES: [&str; 4] = ["top", "bottom", "left", "right"];
const UNIT: [(i64, i64); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];

/// Where one copy lies: turned by half a turn or not, then moved.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    turned: bool,
    by: Pt,
}
impl Spot {
    fn to(self, p: Pt) -> Pt {
        place(p, self.by, self.rot(), false)
    }
    fn from(self, p: Pt) -> Pt {
        let q = p - self.by;
        place(q, Pt::default(), self.rot(), false)
    }
    fn rot(self) -> Angle {
        Angle(if self.turned { 180_000 } else { 0 })
    }
    fn ring(self, r: &[Pt]) -> Vec<Pt> {
        r.iter().map(|p| self.to(*p)).collect()
    }
    /// The side of the board that looks this way on the panel.
    fn side(self, dir: usize) -> usize {
        if self.turned { dir ^ 1 } else { dir }
    }
}
/// The finished arrangement in panel coordinates, from (0, -height) to (width, 0).
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub panel: Panel,
    pub size: Pt,
    /// Size of one board.
    pub board: Pt,
    /// What is left after routing.
    pub material: Vec<Poly>,
    /// The edge of every copy, row by row from the top left.
    pub boards: Vec<Vec<Pt>>,
    /// Boxes around the parts, and whether they are on the back.
    pub parts: Vec<([Pt; 4], bool)>,
    pub score: Vec<(Pt, Pt)>,
    /// Tooling holes and the holes of the tabs: centre and diameter.
    pub holes: Vec<(Pt, Nm)>,
    pub tabs: usize,
    pub fiducials: Vec<Pt>,
    pub text: Option<Drawing>,
    /// Share of the panel that is board, 0 to 1.
    pub used: f64,
    pub findings: Vec<Finding>,
    spots: Vec<Spot>,
}
impl Plan {
    pub fn errors(&self) -> impl Iterator<Item = &Finding> {
        let all = self.findings.iter();
        all.filter(|f| f.severity == Severity::Error)
    }
    fn say(&mut self, severity: Severity, code: &str, message: String) {
        // Every copy has the same problem; it is told once.
        if self.findings.iter().all(|f| f.message != message) {
            self.findings.push(Finding {
                code: code.into(),
                severity,
                message,
                at: None,
                subjects: Vec::new(),
            });
        }
    }
    /// Too little board between a hole and a cut.
    fn web(&mut self, near: f64, what: &str, cut: &str, side: &str) {
        if near < WEB.1 {
            let severity = if near < WEB.0 {
                Severity::Error
            } else {
                Severity::Warning
            };
            let message = format!(
                "{} is {} from {cut} on the {side} side; it needs {} mm of board between",
                capital(what),
                about(near),
                WEB.1 / 1e6
            );
            self.say(severity, "panel.hole", message);
        }
    }
    fn lo(&self) -> Pt {
        Pt::new(0, -self.size.y.0)
    }
    fn hi(&self) -> Pt {
        Pt {
            x: self.size.x,
            y: Nm(0),
        }
    }
}

struct Part {
    name: String,
    ring: [Pt; 4],
    back: bool,
    /// Reaches over the edge of the board.
    over: bool,
}
/// One board in its own coordinates.
struct One {
    outer: Vec<Pt>,
    cutouts: Vec<Vec<Pt>>,
    lo: Pt,
    hi: Pt,
    parts: Vec<Part>,
    /// Pieces of the edges of all copper: ends, half the width and the index of the name.
    copper: Vec<(Pt, Pt, f64, usize)>,
    names: Vec<String>,
    /// Holes without copper: both ends of the tool's way, its radius and the name.
    holes: Vec<(Pt, Pt, f64, String)>,
    said: Vec<(Severity, String)>,
    over: Vec<(String, f64, bool)>,
}
fn area(ring: &[Pt]) -> f64 {
    crate::area(ring) as f64 / 2.0
}
fn closed(ring: &[Pt]) -> impl Iterator<Item = (Pt, Pt)> + '_ {
    let next = ring.iter().cycle().skip(1);
    ring.iter().zip(next).map(|(a, b)| (*a, *b))
}
fn meet(a: &[Pt], b: &[Pt]) -> bool {
    let first = |r: &[Pt], other: &[Pt]| r.first().is_some_and(|p| in_ring(*p, other));
    first(a, b)
        || first(b, a)
        || closed(a).any(|(p, q)| closed(b).any(|(r, s)| segments_touch(p, q, r, s)))
}
fn solid(ring: &[Pt]) -> Poly {
    Poly {
        outer: ring.to_vec(),
        holes: Vec::new(),
    }
}
fn boxed(lo: Pt, hi: Pt) -> Vec<Pt> {
    corners((lo, hi)).to_vec()
}
/// How far it is from p to the nearest crossing with the edges, along one of the four directions.
fn cast(edges: impl Iterator<Item = (Pt, Pt)>, p: Pt, dir: usize) -> Option<i64> {
    let (dx, dy) = UNIT[dir];
    // Along the ray, and across it.
    let turn = |q: Pt| {
        (
            (q.x - p.x).0 * dx + (q.y - p.y).0 * dy,
            (q.x - p.x).0 * dy + (q.y - p.y).0 * dx,
        )
    };
    edges
        .filter_map(|(a, b)| {
            let ((ta, sa), (tb, sb)) = (turn(a), turn(b));
            if (sa > 0) == (sb > 0) {
                return None;
            }
            let run = i128::from(tb - ta) * i128::from(-sa);
            Some(ta + (run / i128::from(sb - sa)) as i64)
        })
        .filter(|t| *t >= 0)
        .min()
}
/// The outer edge and the cut-outs.
fn edge(art: &Art) -> Result<(Vec<Pt>, Vec<Vec<Pt>>), String> {
    let mut all = rings(&art.edges)?.into_iter().map(|r| {
        let mut path: Vec<Pt> = r.iter().flat_map(flatten).collect();
        path.dedup();
        if path.first() == path.last() {
            path.pop();
        }
        path
    });
    let outer = all.next().ok_or("the board has no outline")?;
    Ok((outer, all.collect()))
}
/// The board as every copy has it, without what lies outside its outline, and its measures.
fn copy(art: &Art, absent: &BTreeSet<SymbolId>) -> Result<(trim::Trimmed, One), String> {
    let (outer, cutouts) = edge(art)?;
    let mut own = trim::trim(art, &outer);
    let cut = Art {
        b: &own.board,
        copper: art.copper.clone(),
        drawings: std::mem::take(&mut own.drawings),
        edges: art.edges.clone(),
    };
    let mut one = one(&cut, absent, outer, cutouts)?;
    own.drawings = cut.drawings;
    one.said = std::mem::take(&mut own.said);
    one.over = std::mem::take(&mut own.over);
    Ok((own, one))
}
fn one(
    art: &Art,
    absent: &BTreeSet<SymbolId>,
    outer: Vec<Pt>,
    cutouts: Vec<Vec<Pt>>,
) -> Result<One, String> {
    let (lo, hi) = bounds(outer.iter()).unwrap_or_default();
    let mut out = One {
        cutouts,
        lo,
        hi,
        parts: Vec::new(),
        copper: Vec::new(),
        names: Vec::new(),
        holes: Vec::new(),
        said: Vec::new(),
        over: Vec::new(),
        outer,
    };
    for h in holes(art.b, &art.copper)?.iter().filter(|h| !h.plated) {
        let of = match &h.owner {
            Owner::Pin(id, _) => art.b.footprints.get(id).map_or("", |f| &f.designator),
            _ => "",
        };
        let name = match of {
            "" => "a hole".into(),
            d => format!("the hole of {d}"),
        };
        out.holes.push((h.a, h.b, h.tool.0 as f64 / 2.0, name));
    }
    for f in art
        .b
        .footprints
        .values()
        .filter(|f| !crate::handoff::bare(f))
    {
        let ring = corners(body(f)).map(|q| place(q, f.at, f.rot, f.back));
        let over = !ring.iter().all(|p| in_ring(*p, &out.outer));
        out.parts.push(Part {
            name: f.designator.clone(),
            ring,
            back: f.back,
            over,
        });
    }
    for l in &art.copper {
        for f in features(art, absent, *l)? {
            let of = f.net.map_or(String::new(), |n| format!(" of {n}"));
            let part = |id: &FootprintId| art.b.footprints.get(id).map_or("", |f| &f.designator);
            let name = match &f.owner {
                Owner::Pin(id, _) => format!("a pad of {}", part(id)),
                Owner::Via(_) => format!("a via{of}"),
                Owner::Track(_) => format!("a track{of}"),
                Owner::Zone(..) => format!("the pour{of}"),
                Owner::Drawing => "a drawing on copper".into(),
            };
            let (paths, wide): (Vec<Vec<Pt>>, Nm) = match &f.shape {
                Shape::Fill(q) => {
                    let all = std::iter::once(&q.outer).chain(&q.holes);
                    let close = |r: &Vec<Pt>| r.iter().chain(r.first()).copied().collect();
                    (all.map(close).collect(), Nm(0))
                }
                Shape::Drawing(d) => (crate::common::trace(&d.kind), d.width),
                Shape::Track(t) => (vec![flatten(&t.seg)], t.width),
                Shape::Pad(f, pad) => {
                    let mut r: Vec<Pt> = outline(pad)
                        .into_iter()
                        .map(|q| on_board(f, pad, q))
                        .collect();
                    r.extend(r.first().copied());
                    (vec![r], Nm(0))
                }
                Shape::Via(v) => (vec![vec![v.at, v.at]], v.size),
            };
            let who = out
                .names
                .iter()
                .position(|n| *n == name)
                .unwrap_or_else(|| {
                    out.names.push(name);
                    out.names.len() - 1
                });
            let half = wide.0.max(0) as f64 / 2.0;
            let edges = paths.iter().flat_map(|p| p.windows(2));
            out.copper.extend(edges.map(|w| (w[0], w[1], half, who)));
        }
    }
    Ok(out)
}
impl One {
    fn size(&self) -> Pt {
        self.hi - self.lo
    }
    /// Straight sides and square corners, to a hundredth of a millimetre.
    fn is_box(&self) -> bool {
        let near = |a: Nm, b: Nm| (a - b).0.abs() <= 10_000;
        let on = |p: &Pt| {
            [self.lo.x, self.hi.x].iter().any(|x| near(p.x, *x))
                || [self.lo.y, self.hi.y].iter().any(|y| near(p.y, *y))
        };
        let corner = |c: &Pt| self.outer.iter().any(|p| near(p.x, c.x) && near(p.y, c.y));
        self.outer.iter().all(on) && corners((self.lo, self.hi)).iter().all(corner)
    }
    /// How far a point is outside the box of the board on this side; negative inside.
    fn beyond(&self, p: Pt, side: usize) -> i64 {
        match side {
            0 => (self.lo.y - p.y).0,
            1 => (p.y - self.hi.y).0,
            2 => (self.lo.x - p.x).0,
            _ => (p.x - self.hi.x).0,
        }
    }
    /// The point on the edge that a ray from outside meets first.
    fn foot(&self, side: usize, at: Nm) -> Option<Pt> {
        let (dx, dy) = UNIT[side];
        let p = if side < 2 {
            Pt {
                x: at,
                y: if side == 0 { self.lo.y } else { self.hi.y },
            }
        } else {
            Pt {
                x: if side == 2 { self.lo.x } else { self.hi.x },
                y: at,
            }
        };
        let from = Pt::new(p.x.0 + dx, p.y.0 + dy);
        let t = cast(closed(&self.outer), from, side ^ 1)?;
        Some(Pt::new(from.x.0 - dx * t, from.y.0 - dy * t))
    }
    fn copper_near(&self, p: Pt, r: f64) -> Option<(usize, f64)> {
        let reach = r as i64 + MM;
        let far = |a: Nm, b: Nm, v: Nm, half: i64| {
            a.max(b).0 + half + reach < v.0 || a.min(b).0 - half - reach > v.0
        };
        self.copper
            .iter()
            .filter(|(a, b, half, _)| {
                let half = *half as i64;
                !far(a.x, b.x, p.x, half) && !far(a.y, b.y, p.y, half)
            })
            .map(|(a, b, half, who)| (*who, dist_seg_seg(*a, *b, p, p) - half - r))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }
}

/// A place for a tab on one side of the board, judged on the board itself.
#[derive(Clone, Debug)]
struct Bite {
    /// The holes along the edge.
    holes: Vec<Pt>,
    /// Points on the edge across the whole width of the tab.
    feet: Vec<Pt>,
    bad: u8,
    copper: Option<(usize, f64)>,
    part: Option<usize>,
    /// The nearest hole or cut-out and the board that is left before it.
    web: Option<(f64, String)>,
}
fn bite(one: &One, panel: &Panel, side: usize, at: Nm) -> Result<Bite, String> {
    let t = &panel.tabs;
    let n = (t.width - t.hole).0 / t.pitch.0;
    let half = t.width.0 / 2;
    let along = |by: i64| one.foot(side, Nm(at.0 + by));
    let uneven = || "the edge is not straight enough there".to_string();
    let feet: Option<Vec<Pt>> = [-half, half].into_iter().map(along).collect();
    let on: Option<Vec<Pt>> = (0..=n)
        .map(|i| along((2 * i - n) * t.pitch.0 / 2))
        .collect();
    let (ends, on) = feet.zip(on).ok_or_else(uneven)?;
    let mut feet = vec![ends[0]];
    feet.extend(&on);
    feet.push(ends[1]);
    // A step or a slope of more than 45 degrees.
    let depth = |p: &Pt| one.beyond(*p, side);
    let steep = |w: &[Pt]| (depth(&w[0]) - depth(&w[1])).abs() > t.pitch.0;
    if feet.windows(2).any(steep) {
        return Err(uneven());
    }
    let (dx, dy) = UNIT[side];
    let out = |p: Pt, by: i64| Pt::new(p.x.0 + dx * by, p.y.0 + dy * by);
    let strip = [
        ends[0],
        ends[1],
        out(ends[1], panel.gap.0),
        out(ends[0], panel.gap.0),
    ];
    // The slot on both sides of the tab needs room for the tool. Seen from outside, a wall is a jump of the edge.
    const STEP: i64 = MM / 10;
    let wide = panel.gap.max(ROUTER).0 / STEP;
    for (foot, sign) in [(&ends[0], -1), (&ends[1], 1)] {
        let mut last = depth(foot);
        for i in 1..=wide {
            let Some(p) = along(sign * (half + i * STEP)) else {
                break;
            };
            if depth(&p) - last > 3 * STEP {
                return Err("an inner corner is too close for the router".into());
            }
            last = depth(&p);
        }
    }
    if let Some(p) = one.parts.iter().find(|p| p.over && meet(&p.ring, &strip)) {
        return Err(format!("{} reaches over the edge there", p.name));
    }
    let r = t.hole.0 as f64 / 2.0;
    let judge = |holes: Vec<Pt>| {
        let copper = holes.iter().filter_map(|h| one.copper_near(*h, r));
        let copper = copper
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|c| c.1 < BITE_COPPER.1);
        let close = |p: &Part| {
            closed(&p.ring)
                .any(|(a, b)| holes.iter().any(|h| dist_seg_seg(a, b, *h, *h) - r < PART))
        };
        let part = one.parts.iter().position(close);
        let web = |a: Pt, b: Pt| {
            let edge = feet.windows(2).map(|w| dist_seg_seg(w[0], w[1], a, b));
            let drill = holes.iter().map(|h| dist_seg_seg(a, b, *h, *h) - r);
            edge.chain(drill).fold(f64::MAX, f64::min)
        };
        let drills = one.holes.iter().map(|h| (web(h.0, h.1) - h.2, &h.3[..]));
        let cutouts = one.cutouts.iter().flat_map(|r| closed(r));
        let web = drills
            .chain(cutouts.map(|(a, b)| (web(a, b), "a cut-out")))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|w| w.0 < WEB.1)
            .map(|(d, n)| (d, n.to_owned()));
        // An error counts more than any number of warnings.
        let weight = |near: Option<f64>, least: f64| match near {
            None => 0,
            Some(d) if d < least => 12,
            Some(_) => 2,
        };
        Bite {
            bad: weight(copper.map(|c| c.1), BITE_COPPER.0)
                + weight(web.as_ref().map(|w| w.0), WEB.0)
                + u8::from(part.is_some()),
            web,
            feet: feet.clone(),
            holes,
            copper,
            part,
        }
    };
    // On the edge the board breaks off flush; where copper is near, the holes go just outside.
    let flush = judge(on.clone());
    if flush.copper.is_none() {
        return Ok(flush);
    }
    let outside = judge(on.iter().map(|p| out(*p, t.hole.0 / 2)).collect());
    Ok(if outside.bad <= flush.bad {
        outside
    } else {
        flush
    })
}

fn valid(p: &Panel) -> Result<(), String> {
    let within = |name: &str, v: Nm, lo: f64, hi: f64| {
        let ok = (lo..=hi).contains(&v.to_mm());
        ok.then_some(())
            .ok_or(format!("{name} must be {lo} to {hi} mm, not {}", length(v)))
    };
    if p.rows == 0 || p.columns == 0 || p.rows.saturating_mul(p.columns) > MAX_BOARDS {
        return Err(format!(
            "a panel has 1 to {MAX_BOARDS} boards, not {} x {}",
            p.columns, p.rows
        ));
    }
    within("the gap", p.gap, 0.0, 100.0)?;
    let r = p.rails;
    for (name, v) in SIDES.into_iter().zip([r.top, r.bottom, r.left, r.right]) {
        if v.0 != 0 {
            within(&format!("the {name} rail"), v, 2.0, 100.0)?;
        }
    }
    if p.tooling.0 != 0 {
        within("a tooling hole", p.tooling, 0.5, 10.0)?;
    }
    if p.separation == Separation::Tabs {
        let t = p.tabs;
        if p.gap < ROUTER {
            return Err(format!(
                "the router needs a gap of at least {}",
                length(ROUTER)
            ));
        }
        within("the width of a tab", t.width, 1.0, 50.0)?;
        within("a hole of a tab", t.hole, 0.2, 2.0)?;
        within(
            "the distance of the holes of a tab",
            t.pitch,
            t.hole.to_mm() + 0.2,
            10.0,
        )?;
        if !(1..=20).contains(&t.count) {
            return Err("a side has 1 to 20 tabs".into());
        }
    }
    if let Some(l) = p.limit {
        within("the width of the largest panel", l.x, 10.0, 1000.0)?;
        within("the height of the largest panel", l.y, 10.0, 1000.0)?;
    }
    Ok(())
}
/// Size of the panel for boards of this size.
fn extent(p: &Panel, board: Pt) -> Pt {
    let edge = |rail: Nm| if rail.0 > 0 { (rail + p.gap).0 } else { 0 };
    let all = |n: u32, one: Nm| i64::from(n) * (one + p.gap).0 - p.gap.0;
    Pt::new(
        edge(p.rails.left) + all(p.columns, board.x) + edge(p.rails.right),
        edge(p.rails.top) + all(p.rows, board.y) + edge(p.rails.bottom),
    )
}
fn fits(size: Pt, limit: Pt) -> bool {
    let within = |x, y| size.x <= x && size.y <= y;
    within(limit.x, limit.y) || within(limit.y, limit.x)
}

fn wanted(p: &Project) -> Result<Panel, String> {
    p.panel
        .ok_or_else(|| "the project has no panel; run panel.set or panel.auto first".into())
}
/// The panel of the project. An error is an arrangement that cannot be made at all; `findings` tells what is wrong
/// with one that can.
pub fn panel_plan(p: &Project) -> Result<Plan, String> {
    let panel = wanted(p)?;
    let one = copy(&art(p)?, &not_fitted(p))?.1;
    plan(p, &panel, &one)
}
/// A panel that suits the board: V-score if its shape allows it, otherwise tabs.
pub fn panel_default(p: &Project) -> Result<Panel, String> {
    let one = copy(&art(p)?, &not_fitted(p))?.1;
    let scored = Panel {
        separation: Separation::VScore,
        gap: Nm(0),
        ..Default::default()
    };
    let good = one.is_box() && plan(p, &scored, &one)?.errors().next().is_none();
    Ok(if good { scored } else { Panel::default() })
}
/// As many boards as fit on a panel of this size, in either orientation; of those the smallest panel.
pub fn panel_auto(p: &Project, panel: Panel, limit: Pt) -> Result<Panel, String> {
    let art = art(p)?;
    let size = {
        let (lo, hi) = bounds(edge(&art)?.0.iter()).unwrap_or_default();
        hi - lo
    };
    let mut best: Option<(u32, std::cmp::Reverse<i128>, Panel)> = None;
    for room in [
        limit,
        Pt {
            x: limit.y,
            y: limit.x,
        },
    ] {
        let frame = extent(
            &Panel {
                columns: 0,
                rows: 0,
                ..panel
            },
            size,
        );
        let count = |room: Nm, frame: Nm, one: Nm| {
            let n = (room - frame).0 / (one + panel.gap).0.max(1);
            u32::try_from(n.clamp(0, 100)).unwrap_or(0)
        };
        let columns = count(room.x, frame.x, size.x);
        let rows = count(room.y, frame.y, size.y).min(MAX_BOARDS / columns.max(1));
        let n = columns * rows;
        let next = Panel {
            columns,
            rows,
            limit: Some(limit),
            ..panel
        };
        let e = extent(&next, size);
        let small = std::cmp::Reverse(i128::from(e.x.0) * i128::from(e.y.0));
        if n > 0 && best.as_ref().is_none_or(|b| (n, small) > (b.0, b.1)) {
            best = Some((n, small, next));
        }
    }
    best.map(|b| b.2).ok_or_else(|| {
        let e = extent(&Panel { columns: 1, rows: 1, ..panel }, size);
        format!(
            "not even one board fits: with its rails it needs {} x {}, the largest panel is {} x {}",
            length(e.x), length(e.y), length(limit.x), length(limit.y)
        )
    })
}

fn plan(p: &Project, panel: &Panel, one: &One) -> Result<Plan, String> {
    valid(panel)?;
    let size = extent(panel, one.size());
    let mut out = Plan {
        panel: *panel,
        size,
        board: one.size(),
        ..Default::default()
    };
    let start = |rail: Nm| if rail.0 > 0 { rail + panel.gap } else { Nm(0) };
    let first = out.lo()
        + Pt {
            x: start(panel.rails.left),
            y: start(panel.rails.top),
        };
    let step = one.size()
        + Pt {
            x: panel.gap,
            y: panel.gap,
        };
    for r in 0..panel.rows {
        for c in 0..panel.columns {
            let at = first + Pt::new(i64::from(c) * step.x.0, i64::from(r) * step.y.0);
            let turned = panel.turn && (r + c) % 2 == 1;
            // Turning moves the far corner to where the near one was.
            let by = if turned { at + one.hi } else { at - one.lo };
            out.spots.push(Spot { turned, by });
        }
    }
    for (severity, message) in &one.said {
        out.say(*severity, "panel.outside", message.clone());
    }
    for (what, far, cut) in &one.over {
        // A plated hole that is cut in half is a way to solder the board onto another.
        let half = *cut && panel.separation == Separation::Tabs && *far < panel.gap.0 as f64;
        let (severity, more) = if half {
            (
                Severity::Warning,
                "; it is cut through there, tell the fab about it",
            )
        } else if what.starts_with("a hole") {
            (Severity::Error, "")
        } else {
            (Severity::Error, "; copper must end before it")
        };
        let message = format!(
            "{} reaches {} over the outline{more}",
            capital(what),
            about(*far)
        );
        out.say(severity, "panel.outside", message);
    }
    let limit = panel.limit.unwrap_or(FAB_MAX);
    if !fits(size, limit) {
        let severity = if panel.limit.is_some() {
            Severity::Error
        } else {
            Severity::Warning
        };
        out.say(
            severity,
            "panel.size",
            format!(
                "The panel is {} x {}, larger than {} x {}",
                length(size.x),
                length(size.y),
                length(limit.x),
                length(limit.y)
            ),
        );
    }
    out.boards = out.spots.iter().map(|s| s.ring(&one.outer)).collect();
    let own = |s: &Spot| -> Vec<_> {
        one.parts
            .iter()
            .map(|q| (q.ring.map(|p| s.to(p)), q.back))
            .collect()
    };
    out.parts = out.spots.iter().flat_map(own).collect();
    let whole = area(&one.outer) - one.cutouts.iter().map(|r| area(r)).sum::<f64>();
    out.used = whole * out.spots.len() as f64 / (size.x.0 as f64 * size.y.0 as f64);
    let cutouts: Vec<Poly> = out
        .spots
        .iter()
        .flat_map(|s| one.cutouts.iter().map(|r| solid(&s.ring(r))))
        .collect();
    let sheet = solid(&boxed(out.lo(), out.hi()));
    match panel.separation {
        Separation::VScore => {
            if !one.is_box() {
                return Err("V-score needs a board with four straight sides and square corners; use tabs for this shape".into());
            }
            score(&mut out, one);
            out.material = ops::difference(&[sheet], &cutouts);
        }
        Separation::Tabs => route(&mut out, one, sheet, &cutouts)?,
    }
    reach(&mut out, one);
    rails(&mut out, p, one);
    out.findings.sort_by_key(|f| std::cmp::Reverse(f.severity));
    Ok(out)
}
/// Is there something on this side of the board: another board or a rail?
fn beside(panel: &Panel, i: usize, dir: usize) -> Option<Option<usize>> {
    let (columns, rows) = (panel.columns as usize, panel.rows as usize);
    let (c, r) = (i % columns, i / columns);
    let (last, rail, next) = match dir {
        0 => (r == 0, panel.rails.top, i.wrapping_sub(columns)),
        1 => (r + 1 == rows, panel.rails.bottom, i + columns),
        2 => (c == 0, panel.rails.left, i.wrapping_sub(1)),
        _ => (c + 1 == columns, panel.rails.right, i + 1),
    };
    if last {
        (rail.0 > 0).then_some(None)
    } else {
        Some(Some(next))
    }
}
fn score(out: &mut Plan, one: &One) {
    let (mut lines, mut cut) = (BTreeSet::new(), BTreeSet::new());
    let (lo, hi) = (out.lo(), out.hi());
    for (i, s) in out.spots.iter().enumerate() {
        for dir in (0..4).filter(|d| beside(&out.panel, i, *d).is_some()) {
            cut.insert(s.side(dir));
            let (a, b) = bounds([s.to(one.lo), s.to(one.hi)].iter()).unwrap_or_default();
            lines.insert(match dir {
                0 => (Pt { x: lo.x, y: a.y }, Pt { x: hi.x, y: a.y }),
                1 => (Pt { x: lo.x, y: b.y }, Pt { x: hi.x, y: b.y }),
                2 => (Pt { x: a.x, y: lo.y }, Pt { x: a.x, y: hi.y }),
                _ => (Pt { x: b.x, y: lo.y }, Pt { x: b.x, y: hi.y }),
            });
        }
    }
    out.score = lines.into_iter().collect();
    for side in cut {
        let name = SIDES[side];
        let mut worst: BTreeMap<usize, f64> = BTreeMap::new();
        for (a, b, half, who) in &one.copper {
            let near = -one.beyond(*a, side).max(one.beyond(*b, side)) as f64 - half;
            let w = worst.entry(*who).or_insert(near);
            *w = w.min(near);
        }
        for (who, near) in worst.into_iter().filter(|w| w.1 < SCORE_COPPER.1) {
            let severity = if near < SCORE_COPPER.0 {
                Severity::Error
            } else {
                Severity::Warning
            };
            out.say(
                severity,
                "panel.copper",
                format!(
                    "{} is {} from the V-score on the {name} side; it needs {} mm",
                    capital(&one.names[who]),
                    about(near),
                    SCORE_COPPER.1 / 1e6
                ),
            );
        }
        let cutouts = one.cutouts.iter().map(|r| (&r[..], 0.0, "a cut-out"));
        let drills: Vec<_> = one.holes.iter().map(|h| ([h.0, h.1], h.2, &h.3)).collect();
        let drills = drills.iter().map(|(p, r, n)| (&p[..], *r, n.as_str()));
        for (ring, r, name_) in cutouts.chain(drills) {
            let far = ring.iter().map(|p| one.beyond(*p, side)).max();
            let near = -far.unwrap_or(i64::MIN / 2) as f64 - r;
            out.web(near, name_, "the V-score", name);
        }
        for q in &one.parts {
            let near = -q
                .ring
                .iter()
                .map(|p| one.beyond(*p, side))
                .max()
                .unwrap_or(0);
            if near < -10_000 {
                out.say(Severity::Error, "panel.part", format!(
                    "{} reaches {} over the V-score on the {name} side; use tabs, or no board or rail there",
                    q.name, about(-near as f64)
                ));
            } else if (near as f64) < PART {
                out.say(Severity::Warning, "panel.part", format!(
                    "{} is {} from the V-score on the {name} side and can crack when the panel is broken",
                    q.name, about(near as f64)
                ));
            }
        }
    }
}
/// A measured distance, to a hundredth of a millimetre.
fn about(v: f64) -> String {
    format!("{} mm", (v.max(0.0) / 1e4).round() / 100.0)
}
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}
/// Cuts a slot as wide as the gap around every board, leaves tabs in it and removes what nothing holds.
fn route(out: &mut Plan, one: &One, sheet: Poly, cutouts: &[Poly]) -> Result<(), String> {
    let panel = out.panel;
    let boards: Vec<Poly> = out.boards.iter().map(|r| solid(r)).collect();
    let moat = ops::offset(&boards, panel.gap);
    if moat.is_empty() {
        return Err("the slots around the boards could not be made".into());
    }
    let rest = ops::difference(&[sheet], &moat);
    // Slivers thinner than 1 mm would only break off in the machine.
    let thick = ops::offset(&ops::offset(&rest, Nm(-MM / 2)), Nm(MM * 3 / 4));
    let rest = ops::difference(&rest, &ops::difference(&rest, &thick));
    let held = |p: Pt, dir| {
        let edges = rest
            .iter()
            .flat_map(|q| std::iter::once(&q.outer).chain(&q.holes));
        cast(edges.flat_map(|r| closed(r)), p, dir)
    };
    let mut known: BTreeMap<(usize, i64), Result<Bite, String>> = BTreeMap::new();
    let (mut strips, mut holes) = (Vec::new(), Vec::new());
    for (i, s) in out.spots.clone().into_iter().enumerate() {
        for dir in 0..4 {
            let Some(other) = beside(&panel, i, dir) else {
                continue;
            };
            // Two boards share their tabs.
            if other.is_some_and(|j| j < i) {
                continue;
            }
            let (lo, hi) = bounds([s.to(one.lo), s.to(one.hi)].iter()).unwrap_or_default();
            let (from, to) = if dir < 2 { (lo.x, hi.x) } else { (lo.y, hi.y) };
            // Twice their width for each: the board needs edge between them.
            let room = (to - from).0 / (2 * panel.tabs.width.0);
            let n = i64::from(panel.tabs.count).min(room).max(1);
            let share = (to - from).0 / n;
            let play = ((share - panel.tabs.width.0) / 2).max(0);
            let across = |q: Nm| {
                if dir < 2 {
                    Pt { x: q, y: lo.y }
                } else {
                    Pt { x: lo.x, y: q }
                }
            };
            let local = |s: Spot, at: Nm| {
                let q = s.from(across(at));
                if dir < 2 { q.x } else { q.y }
            };
            for k in 0..n {
                let middle = from.0 + share * k + share / 2;
                // From the middle outwards in steps of half a millimetre.
                let steps = play / (MM / 2);
                let mut why = String::new();
                let mut found: Vec<(u8, i64, i64)> = Vec::new();
                for d in (0..=steps).flat_map(|i| [i, -i]).skip(1) {
                    let at = Nm(middle + d * MM / 2);
                    let mut bad = 0;
                    for (s, dir) in
                        std::iter::once((s, dir)).chain(other.map(|j| (out.spots[j], dir ^ 1)))
                    {
                        let key = (s.side(dir), local(s, at).0);
                        let b = known
                            .entry(key)
                            .or_insert_with(|| bite(one, &panel, key.0, Nm(key.1)));
                        match b {
                            Ok(b) => bad += b.bad,
                            Err(e) => {
                                bad = u8::MAX;
                                if why.is_empty() {
                                    why.clone_from(e);
                                }
                                break;
                            }
                        }
                    }
                    if bad < u8::MAX {
                        found.push((bad, d.abs(), at.0));
                    }
                    if bad == 0 {
                        break;
                    }
                }
                found.sort_unstable();
                let mut done = false;
                for (_, _, at) in found {
                    let mut ends: Vec<(Spot, usize)> = vec![(s, dir)];
                    ends.extend(other.map(|j| (out.spots[j], dir ^ 1)));
                    let made: Option<Vec<_>> = ends
                        .iter()
                        .map(|(s, dir)| {
                            let b = known
                                .get(&(s.side(*dir), local(*s, Nm(at)).0))?
                                .as_ref()
                                .ok()?;
                            let far = other
                                .map(|_| ends.iter().find(|e| e.1 != *dir))
                                .unwrap_or_default();
                            Some((
                                b,
                                strip(*s, *dir, b, far.map(|e| (e.0, &one.outer)), &held)?,
                            ))
                        })
                        .collect();
                    let Some(made) = made else { continue };
                    for ((s, dir), (b, ring)) in ends.iter().zip(made) {
                        strips.push(solid(&ring));
                        holes.extend(b.holes.iter().map(|h| (s.to(*h), panel.tabs.hole)));
                        let side = SIDES[s.side(*dir)];
                        if let Some((who, near)) = b.copper {
                            let severity = if near < BITE_COPPER.0 {
                                Severity::Error
                            } else {
                                Severity::Warning
                            };
                            out.say(severity, "panel.copper", format!(
                                "{} is {} from the holes of a tab on the {side} side; it needs {} mm",
                                capital(&one.names[who]), about(near), BITE_COPPER.1 / 1e6
                            ));
                        }
                        if let Some((near, what)) = &b.web {
                            out.web(*near, what, "a tab", side);
                        }
                        if let Some(q) = b.part {
                            out.say(Severity::Warning, "panel.part", format!(
                                "{} is less than {} mm from a tab on the {side} side and can crack when the panel is broken",
                                one.parts[q].name, PART / 1e6
                            ));
                        }
                    }
                    out.tabs += 1;
                    done = true;
                    break;
                }
                if !done {
                    if why.is_empty() {
                        why = "nothing is opposite it".into();
                    }
                    out.say(
                        Severity::Warning,
                        "panel.tab",
                        format!(
                            "There is no room for a tab on the {} side of a board: {why}",
                            SIDES[s.side(dir)]
                        ),
                    );
                }
            }
        }
    }
    out.holes = holes;
    let all: Vec<Poly> = rest.into_iter().chain(boards).chain(strips).collect();
    let pieces = ops::difference(&all, cutouts);
    let inside = |q: &Poly, p: Pt| in_ring(p, &q.outer) && !q.holes.iter().any(|h| in_ring(p, h));
    let middle = heart(one);
    let piece_of = |p: Pt| pieces.iter().position(|q| inside(q, p));
    let main = out.spots.first().and_then(|s| piece_of(s.to(middle)));
    let loose = out
        .spots
        .iter()
        .filter(|s| piece_of(s.to(middle)) != main)
        .count();
    let r = panel.rails;
    let (lo, hi) = (out.lo(), out.hi());
    let mid = Pt::new((lo.x.0 + hi.x.0) / 2, (lo.y.0 + hi.y.0) / 2);
    let strips = [
        (
            r.top,
            Pt {
                x: mid.x,
                y: lo.y + Nm(r.top.0 / 2),
            },
        ),
        (
            r.bottom,
            Pt {
                x: mid.x,
                y: hi.y - Nm(r.bottom.0 / 2),
            },
        ),
        (
            r.left,
            Pt {
                x: Nm(r.left.0 / 2),
                y: mid.y,
            },
        ),
        (
            r.right,
            Pt {
                x: hi.x - Nm(r.right.0 / 2),
                y: mid.y,
            },
        ),
    ];
    let free = strips.iter().any(|(w, p)| w.0 > 0 && piece_of(*p) != main);
    let parted = main.is_none() || loose > 0 || free;
    if parted {
        let what = if loose > 0 {
            format!("{loose} of the boards")
        } else {
            "A rail".into()
        };
        out.say(Severity::Error, "panel.loose", format!(
            "{what} would fall out of the panel: too few tabs. Add rails, change the tabs or the gap, or move the parts at the edge"
        ));
    }
    // What no tab reaches is routed away, such as the pieces between four round boards.
    out.material = pieces
        .into_iter()
        .enumerate()
        .filter(|(i, _)| parted || Some(*i) == main)
        .map(|(_, q)| q)
        .collect();
    Ok(())
}
/// The tab from the edge of a board to the next solid piece in this direction.
fn strip(
    s: Spot,
    dir: usize,
    b: &Bite,
    other: Option<(Spot, &Vec<Pt>)>,
    held: &impl Fn(Pt, usize) -> Option<i64>,
) -> Option<Vec<Pt>> {
    const OVERLAP: i64 = 50_000;
    let (dx, dy) = UNIT[dir];
    let out = |p: Pt, by: i64| Pt::new(p.x.0 + dx * by, p.y.0 + dy * by);
    let feet: Vec<Pt> = b.feet.iter().map(|p| s.to(*p)).collect();
    let t = |p: &Pt| p.x.0 * dx + p.y.0 * dy;
    let mut far = i64::MIN;
    for p in &feet {
        let next = other.and_then(|(s, r)| cast(closed(&s.ring(r)), *p, dir));
        let d = held(*p, dir).into_iter().chain(next).min()?;
        far = far.max(t(p) + d);
    }
    let near = feet.iter().map(t).min()? - OVERLAP;
    let (a, b) = (*feet.first()?, *feet.last()?);
    let at = |p: Pt, to: i64| out(p, to - t(&p));
    let far = far + OVERLAP;
    Some(vec![at(a, near), at(b, near), at(b, far), at(a, far)])
}
/// A point in the material of the board.
fn heart(one: &One) -> Pt {
    let y = Nm((one.lo.y.0 + one.hi.y.0) / 2 + 1);
    let from = Pt {
        x: one.lo.x - Nm(1),
        y,
    };
    let edges = || {
        std::iter::once(&one.outer)
            .chain(&one.cutouts)
            .flat_map(|r| closed(r))
    };
    let a = cast(edges(), from, 3).unwrap_or_default();
    let b = cast(
        edges(),
        Pt {
            x: from.x + Nm(a + 1),
            y,
        },
        3,
    )
    .unwrap_or_default();
    Pt {
        x: from.x + Nm(a + 1 + b / 2),
        y,
    }
}
/// Parts that hang over the edge must not meet the next board or its parts.
fn reach(out: &mut Plan, one: &One) {
    let over: Vec<&Part> = one.parts.iter().filter(|p| p.over).collect();
    let rails: Vec<Vec<Pt>> = {
        let (lo, hi, r) = (out.lo(), out.hi(), out.panel.rails);
        [
            (
                r.top,
                boxed(
                    lo,
                    Pt {
                        x: hi.x,
                        y: lo.y + r.top,
                    },
                ),
            ),
            (
                r.bottom,
                boxed(
                    Pt {
                        x: lo.x,
                        y: hi.y - r.bottom,
                    },
                    hi,
                ),
            ),
            (
                r.left,
                boxed(
                    lo,
                    Pt {
                        x: lo.x + r.left,
                        y: hi.y,
                    },
                ),
            ),
            (
                r.right,
                boxed(
                    Pt {
                        x: hi.x - r.right,
                        y: lo.y,
                    },
                    hi,
                ),
            ),
        ]
        .into_iter()
        .filter(|r| r.0.0 > 0)
        .map(|r| r.1)
        .collect()
    };
    for q in over {
        let far = (0..4)
            .flat_map(|d| q.ring.iter().map(move |p| one.beyond(*p, d)))
            .max()
            .unwrap_or(0);
        for (i, s) in out.spots.clone().iter().enumerate() {
            let ring = q.ring.map(|p| s.to(p));
            let hit =
                out.spots
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| *j != i)
                    .any(|(j, t)| {
                        meet(&ring, &out.boards[j])
                            || one.parts.iter().any(|x| {
                                x.over && x.back == q.back && meet(&ring, &t.ring(&x.ring))
                            })
                    });
            if hit {
                out.say(Severity::Error, "panel.overhang", format!(
                    "{} hangs {} over the edge and meets the next board or a part of it; widen the gap",
                    q.name, about(far as f64)
                ));
            }
            if rails.iter().any(|r| meet(&ring, r)) {
                out.say(Severity::Warning, "panel.overhang", format!(
                    "{} hangs {} over the edge and covers a rail; its body must not reach below the surface of the board",
                    q.name, about(far as f64)
                ));
            }
        }
    }
}
/// Tooling holes, fiducials and the text on the rails.
fn rails(out: &mut Plan, p: &Project, one: &One) {
    let panel = out.panel;
    if panel.tooling.0 == 0 && !panel.fiducials && !panel.text {
        return;
    }
    let r = panel.rails;
    let flat = r.top.0 > 0 || r.bottom.0 > 0;
    // The side and the width of the rails that carry something.
    let pair = if flat {
        [(0, r.top), (1, r.bottom)]
    } else {
        [(2, r.left), (3, r.right)]
    };
    let pair: Vec<(usize, Nm)> = pair.into_iter().filter(|x| x.1.0 > 0).collect();
    if pair.is_empty() {
        out.say(
            Severity::Info,
            "panel.rail",
            "Without rails there is no place for tooling holes, fiducials and text".into(),
        );
        return;
    }
    let long = if flat { out.size.x } else { out.size.y };
    let (lo, hi) = (out.lo(), out.hi());
    let on = move |side: usize, along: Nm, across: Nm| match side {
        0 => Pt {
            x: lo.x + along,
            y: lo.y + across,
        },
        1 => Pt {
            x: lo.x + along,
            y: hi.y - across,
        },
        2 => Pt {
            x: lo.x + across,
            y: lo.y + along,
        },
        _ => Pt {
            x: hi.x - across,
            y: lo.y + along,
        },
    };
    let lines: Vec<Nm> = out
        .score
        .iter()
        .filter(|(a, b)| if flat { a.x == b.x } else { a.y == b.y })
        .map(|(a, _)| if flat { a.x - lo.x } else { a.y - lo.y })
        .collect();
    // The first place from there that keeps clear of the grooves, seen from both ends.
    let clear = |from: Nm, r: Nm| {
        let need = r + Nm(MM / 2);
        let free = |a: Nm| {
            lines
                .iter()
                .all(|l| (*l - a).0.abs() >= need.0 && (long - *l - a).0.abs() >= need.0)
        };
        let mut steps = (0..40).map(|i| from + Nm(i * MM / 4));
        steps.find(|a| free(*a)).unwrap_or(from)
    };
    let mut end = Nm(0);
    if panel.tooling.0 > 0 {
        let half = Nm(panel.tooling.0 / 2);
        let need = panel.tooling + HOLE_EDGE + HOLE_EDGE;
        for (side, _) in pair.iter().filter(|x| x.1 < need) {
            out.say(
                Severity::Error,
                "panel.rail",
                format!(
                    "The {} rail is too narrow for holes of {}; it needs {}",
                    SIDES[*side],
                    length(panel.tooling),
                    length(need)
                ),
            );
        }
        let a = clear(FROM_END.max(half + HOLE_EDGE), half);
        end = a + half + HOLE_EDGE;
        for (side, wide) in &pair {
            for along in [a, long - a] {
                out.holes
                    .push((on(*side, along, Nm(wide.0 / 2)), panel.tooling));
            }
        }
    }
    if panel.fiducials {
        let a = clear((end + FIDUCIAL_MASK).max(FROM_END), FIDUCIAL_MASK);
        end = a + FIDUCIAL_MASK;
        let mut spots: Vec<(usize, Nm, Nm)> = pair
            .iter()
            .flat_map(|(s, w)| [(*s, *w, a), (*s, *w, long - a)])
            .collect();
        // Three, so that a panel put in the wrong way round is noticed.
        spots.truncate(3);
        for (side, wide, along) in spots {
            let need = Nm(2 * FIDUCIAL_MASK.0 + MM);
            if wide < need {
                out.say(
                    Severity::Error,
                    "panel.rail",
                    format!(
                        "The {} rail is too narrow for fiducials; it needs {}",
                        SIDES[side],
                        length(need)
                    ),
                );
            }
            // As far from the edge as it goes: the rails of the machine cover the first millimetres.
            let across = Nm(3_850_000)
                .min(wide - FIDUCIAL_MASK - Nm(MM / 2))
                .max(Nm(wide.0 / 2));
            out.fiducials.push(on(side, along, across));
        }
    }
    let marks = out.fiducials.iter().map(|c| (*c, FIDUCIAL_MASK.0));
    let marks = marks.chain(out.holes.iter().map(|(c, d)| (*c, d.0 / 2)));
    let marks: Vec<Vec<Pt>> = marks
        .map(|(c, r)| boxed(c - Pt::new(r, r), c + Pt::new(r, r)))
        .collect();
    let over = |s: &Spot, q: &Part| {
        let ring = s.ring(&q.ring);
        q.over && marks.iter().any(|m| meet(&ring, m))
    };
    let hidden: Vec<String> = one
        .parts
        .iter()
        .filter(|q| out.spots.iter().any(|s| over(s, q)))
        .map(|q| format!("{} covers a fiducial or a tooling hole on a rail", q.name))
        .collect();
    for m in hidden {
        out.say(Severity::Error, "panel.overhang", m);
    }
    if end.0 * 2 > long.0 {
        out.say(
            Severity::Error,
            "panel.rail",
            format!(
                "A panel of {} is too short for the holes and fiducials on its rails",
                length(long)
            ),
        );
    }
    if panel.text {
        let clean = |s: &str| s.replace(char::is_control, " ").trim().to_owned();
        let mut words = vec![clean(title(p))];
        words.extend(
            Some(clean(info(p, "revision")))
                .filter(|v| !v.is_empty())
                .map(|v| format!("rev {v}")),
        );
        words.push(clean(info(p, "date")));
        words.push(format!("{}x{}", panel.columns, panel.rows));
        words.retain(|w| !w.is_empty());
        let text = words.join("  ");
        let (side, wide) = pair[0];
        let room = (long.0 - 2 * end.0 - 2 * MM).max(0);
        let n = i64::try_from(text.chars().count()).unwrap_or(i64::MAX / 8);
        // A letter and its space are as wide as the letter is high.
        let height = Nm((3 * MM / 2).min(wide.0 - MM).min(room / n.max(1)));
        if height.0 < MM * 4 / 5 {
            out.say(
                Severity::Warning,
                "panel.text",
                "The text does not fit on the rail and is left out".into(),
            );
        } else {
            out.text = Some(Drawing {
                layer: F_SILK,
                width: Nm(height.0 * 15 / 100),
                kind: DrawingKind::Text {
                    at: on(side, Nm(long.0 / 2), Nm(wide.0 / 2)),
                    text,
                    height,
                    rot: Angle(if flat { 0 } else { 90_000 }),
                },
            });
        }
    }
}
