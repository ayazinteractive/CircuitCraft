//! Fabrication outputs. The Gerber/Excellon y axis points up; it is flipped only when writing.
mod bom;
pub mod common;
mod fabrication;
mod features;
pub mod font;
mod handoff;
mod ipc2581;
mod ipc356;
mod layers;
mod list;
mod odb;
mod panel;
mod pdf;
mod picture;
mod schematic;
mod sheet;
mod tar;
pub use bom::{
    Bom, bom, bom_csv, not_fitted, pick_place_csv, placed_angle, same_field, without_symbol,
};
use cc_geom::{cross, place};
use cc_model::*;
use common::{HEIGHT, bare_hole, centre, designators, outline};
pub use fabrication::{Controlled, fabrication, impedances, stackup};
use features::{Shape, features, halves, holes, sides};
pub use handoff::{bare, now, reserved};
pub use ipc356::ipc356;
pub use ipc2581::ipc2581;
pub use layers::board_layers;
pub use odb::{odb, odb_tgz};
pub use panel::{Plan, panel_auto, panel_board, panel_default, panel_files, panel_plan};
pub use picture::{Shot, board_svg, sheet_svg};
pub use sheet::{pdf, title, variant};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
pub use tar::untar;

const HAIRLINE: Nm = Nm(100_000);

/// One Gerber layer: aperture table and drawing body.
#[derive(Default)]
struct Plot {
    apertures: BTreeMap<String, usize>,
    body: String,
}
/// In the 4.6 format, mm is exactly nanometres.
fn xy(p: Pt) -> String {
    format!("X{}Y{}", p.x.0, -p.y.0)
}
fn mm(v: Nm) -> String {
    let a = v.0.unsigned_abs();
    let sign = if v.0 < 0 { "-" } else { "" };
    format!("{sign}{}.{:06}", a / 1_000_000, a % 1_000_000)
}
impl Plot {
    fn line(&mut self, s: &str) {
        self.body.push_str(s);
        self.body.push('\n');
    }
    fn select(&mut self, def: String) {
        let next = self.apertures.len() + 10;
        let d = *self.apertures.entry(def).or_insert(next);
        self.line(&format!("D{d}*"));
    }
    fn pen(&mut self, width: Nm) {
        let w = if width.0 > 0 { width } else { HAIRLINE };
        self.select(format!("C,{}", mm(w)));
    }
    fn region(&mut self, ring: &[Pt]) {
        let Some(first) = ring.first().filter(|_| ring.len() > 2) else {
            return;
        };
        self.line("G36*");
        self.line(&format!("{}D02*\nG01*", xy(*first)));
        for p in ring.iter().skip(1).chain([first]) {
            self.line(&format!("{}D01*", xy(*p)));
        }
        self.line("G37*");
    }
    fn stroke(&mut self, seg: &Seg, width: Nm) {
        self.pen(width);
        let (a, b, arc) = match seg {
            Seg::Line { a, b } => (*a, *b, None),
            Seg::Arc { a, mid, b } => (
                *a,
                *b,
                centre(*a, *mid, *b).map(|c| (c, cross(*a, *mid, *b) > 0)),
            ),
        };
        self.line(&format!("{}D02*", xy(a)));
        match arc {
            None => self.line(&format!("G01*\n{}D01*", xy(b))),
            Some((c, clockwise)) => {
                let (g, d) = (if clockwise { "G02" } else { "G03" }, c - a);
                self.line(&format!("{g}*\n{}I{}J{}D01*\nG01*", xy(b), d.x.0, -d.y.0));
            }
        }
    }
    fn ring(&mut self, ring: &[Pt], width: Nm) {
        sides(ring).for_each(|s| self.stroke(&s, width));
    }
    fn drawing(&mut self, d: &Drawing, edge: bool) {
        match &d.kind {
            DrawingKind::Seg(s) => self.stroke(s, d.width),
            DrawingKind::Circle { c, r } if !edge && d.width.0 <= 0 => {
                self.select(format!("C,{}", mm(Nm(r.0 * 2))));
                self.line(&format!("{}D03*", xy(*c)));
            }
            DrawingKind::Circle { c, r } => {
                halves(*c, *r).iter().for_each(|s| self.stroke(s, d.width));
            }
            // Filled polygons are drawn first, with their holes, in `fills`.
            DrawingKind::Poly(p) => {
                if edge || d.width.0 > 0 {
                    for ring in std::iter::once(&p.outer).chain(&p.holes) {
                        self.ring(ring, d.width);
                    }
                }
            }
            // `draw_text` has turned it into segments.
            DrawingKind::Text { .. } => {}
        }
    }
    /// Largest area first: an island inside a hole is drawn after the LPC that opens the hole.
    fn fills(&mut self, mut polys: Vec<Poly>) {
        polys.sort_by_key(|p| std::cmp::Reverse(area(&p.outer)));
        for p in &polys {
            self.region(&p.outer);
            if !p.holes.is_empty() {
                self.line("%LPC*%");
                p.holes.iter().for_each(|h| self.region(h));
                self.line("%LPD*%");
            }
        }
    }
    fn pad(&mut self, f: &Placed, pad: &Pad) {
        let to_board = |p: Pt| place(place(p, pad.at, pad.rot, false), f.at, f.rot, f.back);
        let at = to_board(Pt::default());
        let straight =
            (i64::from(f.rot.0) + i64::from(pad.rot.0)) % 90_000 == 0 && f.rot.0 % 90_000 == 0;
        let corner = to_board(Pt::new(pad.size.x.0 / 2 * 2, pad.size.y.0 / 2 * 2)) - at;
        let (w, h) = (Nm(corner.x.0.abs()), Nm(corner.y.0.abs()));
        let round = pad.size.x == pad.size.y;
        let code = match pad.shape {
            PadShape::Round | PadShape::Oval if round => Some(format!("C,{}", mm(pad.size.x))),
            PadShape::Round | PadShape::Oval if straight => Some(format!("O,{}X{}", mm(w), mm(h))),
            PadShape::Rect if straight => Some(format!("R,{}X{}", mm(w), mm(h))),
            _ => None,
        };
        if let Some(code) = code {
            self.select(code);
            self.line(&format!("{}D03*", xy(at)));
        } else {
            let ring: Vec<Pt> = outline(pad).into_iter().map(to_board).collect();
            self.region(&ring);
        }
    }
    fn finish(self, function: &str, negative: bool) -> Vec<u8> {
        let polarity = if negative { "Negative" } else { "Positive" };
        let mut out = format!(
            "%TF.GenerationSoftware,CircuitCraft,cc-fab,{}*%\n%TF.SameCoordinates,Original*%\n%TF.FileFunction,{function}*%\n",
            env!("CARGO_PKG_VERSION")
        );
        if function != "Profile,NP" {
            let _ = writeln!(out, "%TF.FilePolarity,{polarity}*%");
        }
        out.push_str("%FSLAX46Y46*%\n%MOMM*%\n%LPD*%\nG75*\nG01*\n");
        let mut table: Vec<_> = self.apertures.into_iter().collect();
        table.sort_by_key(|(_, d)| *d);
        for (def, d) in table {
            let _ = writeln!(out, "%ADD{d}{def}*%");
        }
        out.push_str(&self.body);
        out.push_str("M02*\n");
        out.into_bytes()
    }
}
fn area(ring: &[Pt]) -> i128 {
    let o = ring.first().copied().unwrap_or_default();
    ring.windows(2)
        .map(|w| cross(o, w[0], w[1]))
        .sum::<i128>()
        .abs()
}
/// For a footprint on the back, the layer moves to the opposite side.
fn side(l: LayerId, back: bool, copper: &[LayerId]) -> LayerId {
    if !back {
        return l;
    }
    if let Some(i) = copper.iter().position(|c| *c == l) {
        return copper[copper.len() - 1 - i];
    }
    match l {
        F_CU => B_CU,
        B_CU => F_CU,
        F_MASK => B_MASK,
        B_MASK => F_MASK,
        F_SILK => B_SILK,
        B_SILK => F_SILK,
        F_PASTE => B_PASTE,
        B_PASTE => F_PASTE,
        // Adhesive, courtyard and fabrication drawing: even numbers are the back.
        LayerId(n @ (32 | 33 | 46..=49)) => LayerId(n ^ 1),
        other => other,
    }
}
fn moved(d: &Drawing, f: &Placed) -> Drawing {
    let t = |p: &Pt| place(*p, f.at, f.rot, f.back);
    let ring = |r: &Vec<Pt>| r.iter().map(t).collect::<Vec<_>>();
    let kind = match &d.kind {
        DrawingKind::Seg(Seg::Line { a, b }) => DrawingKind::Seg(Seg::Line { a: t(a), b: t(b) }),
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => DrawingKind::Seg(Seg::Arc {
            a: t(a),
            mid: t(mid),
            b: t(b),
        }),
        DrawingKind::Circle { c, r } => DrawingKind::Circle { c: t(c), r: *r },
        DrawingKind::Poly(p) => DrawingKind::Poly(Poly {
            outer: ring(&p.outer),
            holes: p.holes.iter().map(ring).collect(),
        }),
        DrawingKind::Text {
            at,
            text,
            height,
            rot,
        } => {
            let turn = i64::from(rot.0) * if f.back { -1 } else { 1 };
            let r = (i64::from(f.rot.0) + turn).rem_euclid(360_000) as i32;
            // Text that ends up upside down is turned by half a turn.
            let upside = (90_001..=270_000).contains(&r);
            DrawingKind::Text {
                at: t(at),
                text: text.clone(),
                height: *height,
                rot: Angle(if upside { r - 180_000 } else { r }),
            }
        }
    };
    Drawing { kind, ..d.clone() }
}
/// Is the layer read from below? Its text is mirrored.
fn below(l: LayerId) -> bool {
    [
        B_CU,
        B_SILK,
        B_MASK,
        B_PASTE,
        LayerId(32),
        LayerId(46),
        LayerId(48),
    ]
    .contains(&l)
}
/// Expands text to lines; everything else stays as it is.
fn draw_text(d: Drawing) -> Vec<Drawing> {
    match &d.kind {
        DrawingKind::Text {
            at,
            text,
            height,
            rot,
        } => {
            let width = if d.width.0 > 0 {
                d.width
            } else {
                Nm(height.0 / 100 * 15)
            };
            font::strokes(text, *at, *height, *rot, below(d.layer))
                .into_iter()
                .map(|s| Drawing {
                    layer: d.layer,
                    width,
                    kind: DrawingKind::Seg(s),
                })
                .collect()
        }
        _ => vec![d],
    }
}
/// Does the pad leave an opening on this mask or paste layer, or copper on this copper layer?
fn opens(pad: &Pad, f: &Placed, layer: LayerId, copper: &[LayerId]) -> bool {
    // A pad with a hole is also on the inner layers, as the connectivity, the DRC and the KiCad file have it.
    let through = pad.drill.is_some() && pad.layers.iter().any(|l| copper.contains(l));
    if copper.contains(&layer) && (through || bare_hole(pad)) {
        return !bare_hole(pad);
    }
    pad.layers.iter().any(|l| side(*l, f.back, copper) == layer)
}

/// The board as it is plotted: footprints moved to their places and text turned into lines.
struct Art<'a> {
    b: &'a Board,
    /// From the top to the bottom.
    copper: Vec<LayerId>,
    drawings: Vec<Drawing>,
    edges: Vec<Drawing>,
}
fn art(p: &Project) -> Result<Art<'_>, String> {
    let b = p.board.as_ref().ok_or("project has no board")?;
    let mut copper: Vec<LayerId> = b
        .layers
        .iter()
        .filter(|l| l.kind == LayerKind::Copper)
        .map(|l| l.id)
        .collect();
    copper.sort();
    copper.dedup();
    if copper.is_empty() {
        return Err("board has no copper layer".into());
    }
    let zone_layers = b
        .zones
        .values()
        .filter(|z| !z.keepout)
        .flat_map(|z| &z.layers);
    if let Some(l) = b
        .tracks
        .values()
        .map(|t| &t.layer)
        .chain(zone_layers)
        .find(|l| !copper.contains(l))
    {
        return Err(format!(
            "track or zone is on a copper layer the board does not have: {}",
            l.0
        ));
    }

    let absent = not_fitted(p);
    let mut drawings: Vec<Drawing> = b.drawings.values().cloned().collect();
    for f in b.footprints.values() {
        let fitted = is_fitted(f, &absent);
        drawings.extend(f.footprint.drawings.iter().filter_map(|d| {
            let mut d = moved(d, f);
            d.layer = side(d.layer, f.back, &copper);
            (fitted || ![F_PASTE, B_PASTE].contains(&d.layer)).then_some(d)
        }));
    }
    for (id, at) in designators(b) {
        let Some(f) = b.footprints.get(&id) else {
            continue;
        };
        drawings.push(Drawing {
            layer: if f.back { B_SILK } else { F_SILK },
            width: Nm(HEIGHT.0 / 100 * 15),
            kind: DrawingKind::Text {
                at,
                text: f.designator.clone(),
                height: HEIGHT,
                rot: Angle(0),
            },
        });
    }
    let drawings: Vec<Drawing> = drawings.into_iter().flat_map(draw_text).collect();
    // The board edge is the `outline` list; it goes to the edge file whatever its layer field says.
    let mut edges: Vec<Drawing> = b.outline.iter().cloned().flat_map(draw_text).collect();
    edges.extend(drawings.iter().filter(|d| d.layer == EDGE).cloned());
    if edges.is_empty() {
        return Err("the board has no outline; draw one or run board.outline first".into());
    }
    Ok(Art {
        b,
        copper,
        drawings,
        edges,
    })
}
/// Is the part assembled? `absent` comes from `not_fitted`; a part without a symbol says it itself.
pub fn is_fitted(f: &Placed, absent: &BTreeSet<SymbolId>) -> bool {
    f.symbol.map_or(!f.not_fitted, |s| !absent.contains(&s))
}
/// An old or missing fill would plot a board without its pours.
pub fn check_fills(b: &Board) -> Result<(), String> {
    match b
        .zones
        .values()
        .find(|z| !z.keepout && z.filled_at.is_none())
    {
        None => Ok(()),
        Some(z) => {
            let net = z.net.as_ref().map_or("no net", |n| &n.0);
            Err(format!(
                "zone fill is stale or empty ({net}): run pour.fill first"
            ))
        }
    }
}

/// What a manufacturer asks for first. `None` when the board has no track or no hole.
pub struct Facts {
    pub copper_layers: usize,
    pub size: Pt,
    pub track: Option<Nm>,
    pub drill: Option<Nm>,
}
pub fn facts(p: &Project) -> Result<Facts, String> {
    let Art {
        b, copper, edges, ..
    } = art(p)?;
    let edge: Vec<Pt> = edges
        .iter()
        .flat_map(|d| common::trace(&d.kind))
        .flatten()
        .collect();
    let (lo, hi) = common::bounds(edge.iter()).unwrap_or_default();
    let pads = b.footprints.values().flat_map(|f| &f.footprint.pads);
    let holes = pads.filter_map(|q| q.drill.as_ref().map(|d| d.size.x.min(d.size.y)));
    Ok(Facts {
        copper_layers: copper.len(),
        size: hi - lo,
        track: b.tracks.values().map(|t| t.width).min(),
        drill: b.vias.values().map(|v| v.drill).chain(holes).min(),
    })
}

pub fn gerbers(p: &Project) -> Result<Vec<(String, Vec<u8>)>, String> {
    let art = art(p)?;
    check_fills(art.b)?;
    plots(&art, &not_fitted(p))
}
fn plots(art: &Art, absent: &BTreeSet<SymbolId>) -> Result<Vec<(String, Vec<u8>)>, String> {
    let (b, copper) = (art.b, &art.copper);
    let mut out = Vec::new();
    let n = copper.len();
    let mut targets: Vec<(LayerId, String, String)> = copper
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let place = if i == 0 {
                "Top"
            } else if i + 1 == n {
                "Bot"
            } else {
                "Inr"
            };
            (
                *l,
                format!("copper-L{}.gbr", i + 1),
                format!("Copper,L{},{place}", i + 1),
            )
        })
        .collect();
    for (l, name, function) in [
        (F_MASK, "mask-top.gbr", "Soldermask,Top"),
        (B_MASK, "mask-bottom.gbr", "Soldermask,Bot"),
        (F_SILK, "silk-top.gbr", "Legend,Top"),
        (B_SILK, "silk-bottom.gbr", "Legend,Bot"),
        (F_PASTE, "paste-top.gbr", "Paste,Top"),
        (B_PASTE, "paste-bottom.gbr", "Paste,Bot"),
    ] {
        targets.push((l, name.into(), function.into()));
    }
    // Any other layer only when something was drawn on it on the board itself.
    let known: Vec<LayerId> = targets.iter().map(|t| t.0).chain([EDGE]).collect();
    let others: BTreeSet<LayerId> = b.drawings.values().map(|d| d.layer).collect();
    for l in others.into_iter().filter(|l| !known.contains(l)) {
        let (name, function) = match l.0 {
            49 => ("fab-top.gbr".into(), "AssemblyDrawing,Top".into()),
            48 => ("fab-bottom.gbr".into(), "AssemblyDrawing,Bot".into()),
            n => (format!("layer-{n}.gbr"), format!("OtherDrawing,Layer {n}")),
        };
        targets.push((l, name, function));
    }
    for (layer, name, function) in targets {
        let mut plot = Plot::default();
        let all = features(art, absent, layer)?;
        let polys = all.iter().filter_map(|f| match f.shape {
            Shape::Fill(q) => Some(q.clone()),
            _ => None,
        });
        plot.fills(polys.collect());
        let mut dark = true;
        for f in &all {
            if f.dark != dark {
                dark = f.dark;
                plot.line(if dark { "%LPD*%" } else { "%LPC*%" });
            }
            match &f.shape {
                Shape::Fill(_) => {}
                Shape::Drawing(d) => plot.drawing(d, false),
                Shape::Track(t) => plot.stroke(&t.seg, t.width),
                Shape::Pad(f, pad) => plot.pad(f, pad),
                Shape::Via(v) => {
                    plot.select(format!("C,{}", mm(v.size)));
                    plot.line(&format!("{}D03*", xy(v.at)));
                }
            }
        }
        out.push((
            name,
            plot.finish(&function, function.starts_with("Soldermask")),
        ));
    }
    let mut plot = Plot::default();
    art.edges.iter().for_each(|d| plot.drawing(d, true));
    out.push(("edge.gbr".into(), plot.finish("Profile,NP", false)));
    out.extend(drills(b, copper)?);
    Ok(out)
}
fn span(v: &Via, copper: &[LayerId]) -> Result<(usize, usize), String> {
    let at = |l: LayerId| {
        copper.iter().position(|c| *c == l).ok_or(format!(
            "via is on a layer the board does not have: {}",
            l.0
        ))
    };
    let (a, b) = (at(v.from)?, at(v.to)?);
    Ok((a.min(b), a.max(b)))
}
type Tools = BTreeMap<Nm, Vec<(Pt, Pt)>>;
fn drills(b: &Board, copper: &[LayerId]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let full = (0, copper.len() - 1);
    // Both files are always written, even if empty: a missing file must differ from a board without holes.
    let mut files: BTreeMap<(bool, usize, usize), Tools> = [true, false]
        .map(|plated| ((plated, full.0, full.1), Tools::new()))
        .into();
    for h in holes(b, copper)? {
        let tools = files.entry((h.plated, h.from, h.to)).or_default();
        tools.entry(h.tool).or_default().push((h.a, h.b));
    }
    Ok(files
        .into_iter()
        .map(|((plated, from, to), tools)| {
            let (name, kind) = match (plated, (from, to) == full) {
                (false, _) => ("drill-npth.drl".into(), "NPTH"),
                (true, true) => ("drill-pth.drl".into(), "PTH"),
                (true, false) => {
                    let outer = from == full.0 || to == full.1;
                    (
                        format!("drill-pth-L{}-L{}.drl", from + 1, to + 1),
                        if outer { "Blind" } else { "Buried" },
                    )
                }
            };
            let class = if plated { "Plated" } else { "NonPlated" };
            let mut s = format!(
                "M48\n; #@! TF.FileFunction,{class},{},{},{kind}\nFMAT,2\nMETRIC\n",
                from + 1,
                to + 1
            );
            for (i, d) in tools.keys().enumerate() {
                let _ = writeln!(s, "T{}C{}", i + 1, mm(*d));
            }
            s.push_str("%\nG90\nG05\n");
            let at = |p: Pt| format!("X{}Y{}", mm(p.x), mm(Nm(-p.y.0)));
            for (i, holes) in tools.values().enumerate() {
                let _ = writeln!(s, "T{}", i + 1);
                for (a, b) in holes {
                    let slot = if a == b {
                        String::new()
                    } else {
                        format!("G85{}", at(*b))
                    };
                    let _ = writeln!(s, "{}{slot}", at(*a));
                }
            }
            s.push_str("M30\n");
            (name, s.into_bytes())
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(a: f64, b: f64) -> Vec<Pt> {
        vec![Pt::mm(a, a), Pt::mm(b, a), Pt::mm(b, b), Pt::mm(a, b)]
    }
    fn board() -> Project {
        let pad = |shape, x, drill: Option<Drill>, layers: &[LayerId]| Pad {
            margin: Default::default(),
            number: "1".into(),
            at: Pt::mm(x, 0.0),
            rot: Angle(0),
            size: Pt::mm(2.0, 1.0),
            shape,
            drill,
            layers: layers.to_vec(),
        };
        let slot = Drill {
            size: Pt::mm(1.0, 0.5),
            plated: true,
        };
        let npth = Drill {
            size: Pt::mm(0.8, 0.8),
            plated: false,
        };
        let placed = |rot, back| Placed {
            symbol: None,
            designator: if back { "U10" } else { "U2" }.into(),
            footprint: Footprint {
                pads: vec![
                    pad(PadShape::Rect, 1.0, None, &[F_CU, F_MASK, F_PASTE]),
                    pad(
                        PadShape::Oval,
                        4.0,
                        Some(slot.clone()),
                        &[F_CU, B_CU, F_MASK, B_MASK],
                    ),
                    pad(PadShape::Round, 7.0, Some(npth.clone()), &[]),
                ],
                ..Default::default()
            },
            at: Pt::mm(10.0, 5.0),
            rot: Angle(rot),
            back,
            locked: false,
            nets: BTreeMap::new(),
            not_fitted: false,
            value: String::new(),
        };
        let layer = |id, kind| Layer {
            id,
            name: "../x".into(),
            kind,
            thickness: Nm(0),
            epsilon_r: None,
        };
        let edge = DrawingKind::Poly(Poly {
            outer: square(0.0, 20.0),
            holes: vec![],
        });
        let mut b = Board {
            layers: vec![
                layer(B_CU, LayerKind::Copper),
                layer(LayerId(1), LayerKind::Copper),
                layer(F_CU, LayerKind::Copper),
            ],
            outline: vec![Drawing {
                layer: EDGE,
                width: Nm(0),
                kind: edge,
            }],
            ..Default::default()
        };
        b.footprints.insert(FootprintId(1), placed(90_000, false));
        b.footprints.insert(FootprintId(2), placed(45_000, true));
        let via = |to| Via {
            net: None,
            at: Pt::mm(3.0, 4.0),
            size: Nm::mm(0.6),
            drill: Nm::mm(0.3),
            from: F_CU,
            to,
            locked: false,
            finish: Default::default(),
        };
        b.vias.insert(ViaId(1), via(B_CU));
        b.vias.insert(ViaId(2), via(LayerId(1)));
        let arc = Seg::Arc {
            a: Pt::mm(0.0, 0.0),
            mid: Pt::mm(1.0, -1.0),
            b: Pt::mm(2.0, 0.0),
        };
        b.tracks.insert(
            TrackId(1),
            Track {
                net: None,
                layer: F_CU,
                width: Nm::mm(0.25),
                seg: arc,
                locked: false,
            },
        );
        // The island comes first on purpose: when written it must move after the LPC of the hole.
        let fill = vec![
            Poly {
                outer: square(8.0, 9.0),
                holes: vec![],
            },
            Poly {
                outer: square(1.0, 19.0),
                holes: vec![square(7.0, 10.0)],
            },
        ];
        b.zones.insert(
            ZoneId(1),
            Zone {
                net: Some(NetName("0".into())),
                layers: vec![B_CU],
                outline: square(1.0, 19.0),
                priority: 0,
                keepout: false,
                fill: [(B_CU, fill)].into(),
                filled_at: Some(1),
            },
        );
        Project {
            board: Some(b),
            ..Default::default()
        }
    }
    fn file(p: &Project, name: &str) -> String {
        let files = gerbers(p).unwrap();
        let f = files.into_iter().find(|f| f.0 == name).unwrap();
        String::from_utf8(f.1).unwrap()
    }
    #[test]
    fn margins_change_the_openings_and_not_the_copper() {
        let mut p = board();
        let id = FootprintId(1);
        let f = p
            .board
            .as_mut()
            .unwrap()
            .footprints
            .values()
            .next()
            .unwrap()
            .clone();
        let pad = Pad {
            size: Pt::mm(2.0, 1.0),
            shape: PadShape::Rect,
            margin: PadMargin {
                mask: Nm::mm(0.1),
                paste: Nm::mm(-0.05),
                paste_ratio: -0.1,
            },
            ..f.footprint.pads[0].clone()
        };
        let size = |pad: &Pad, l| common::opening(pad, l).first().map(|q| q.size);
        assert_eq!(size(&pad, F_CU), Some(Pt::mm(2.0, 1.0)));
        assert_eq!(size(&pad, F_MASK), Some(Pt::mm(2.2, 1.2)));
        assert_eq!(size(&pad, F_PASTE), Some(Pt::mm(1.5, 0.7)));
        let mut shut = pad.clone();
        shut.margin.mask = Nm::mm(-0.5);
        assert_eq!(size(&shut, F_MASK), None);
        shut.shape = PadShape::Polygon(square(-0.5, 0.5));
        shut.size = Pt::mm(1.0, 1.0);
        assert_eq!(size(&shut, F_MASK), None);
        shut.margin.mask = Nm::mm(0.2);
        let grown = common::outline(&common::opening(&shut, F_MASK)[0]);
        assert_eq!(grown.iter().map(|q| q.x).max(), Some(Nm::mm(0.7)));
        let b = p.board.as_mut().unwrap();
        b.footprints.clear();
        let footprint = Footprint {
            pads: vec![pad],
            ..Default::default()
        };
        let one = Placed {
            footprint,
            rot: Angle(0),
            back: false,
            ..f
        };
        b.footprints.insert(id, one);
        let files = gerbers(&p).unwrap();
        let text = |n: &str| {
            let f = files.iter().find(|f| f.0.contains(n)).unwrap();
            String::from_utf8(f.1.clone()).unwrap()
        };
        assert!(
            text("mask-top").contains("R,2.200000X1.200000"),
            "{}",
            text("mask-top")
        );
        assert!(text("paste-top").contains("R,1.500000X0.700000"));
    }
    #[test]
    fn copper_flips_y_and_uses_apertures() {
        let top = file(&board(), "copper-L1.gbr");
        for want in [
            "%FSLAX46Y46*%",
            "%MOMM*%",
            "%TF.FileFunction,Copper,L1,Top*%",
            "R,1.000000X2.000000*%",
            "O,1.000000X2.000000*%",
            "C,0.600000*%",
            // 90 degrees counterclockwise: the pad moves up on screen, y is -5+1.
            "X10000000Y-4000000D03*",
            "X3000000Y-4000000D03*",
            // An arc from left to right over the top is clockwise.
            "G02*\nX2000000Y0I1000000J0D01*",
        ] {
            assert!(top.contains(want), "{want}\n{top}");
        }
        assert!(top.ends_with("M02*\n"));
    }
    #[test]
    fn back_pads_are_regions_and_islands_follow_holes() {
        let bottom = file(&board(), "copper-L3.gbr");
        assert!(bottom.contains("Copper,L3,Bot"));
        let hole = bottom.find("X7000000Y-7000000D02*").unwrap();
        let island = bottom.find("X8000000Y-8000000D02*").unwrap();
        assert!(bottom.find("%LPC*%").unwrap() < hole && hole < island);
        assert_eq!(bottom.matches("G36*").count(), 5); // fill, hole, island, two rotated pads
        assert!(file(&board(), "mask-bottom.gbr").contains("Negative"));
        assert_eq!(file(&board(), "mask-bottom.gbr").matches("G36*").count(), 2);
        assert!(file(&board(), "edge.gbr").contains("X20000000Y-20000000D01*"));
    }
    #[test]
    fn a_copper_only_pad_stays_under_the_mask() {
        let mut p = board();
        let open = |p: &Project, name| file(p, name).matches("D03*").count();
        let (mask, paste) = (open(&p, "mask-top.gbr"), open(&p, "paste-top.gbr"));
        for f in p.board.as_mut().unwrap().footprints.values_mut() {
            f.footprint.pads[0].layers = vec![F_CU];
        }
        assert!(open(&p, "mask-top.gbr") < mask && open(&p, "paste-top.gbr") < paste);
    }
    #[test]
    fn drills_split_by_plating_and_span() {
        let pth = file(&board(), "drill-pth.drl");
        assert!(pth.contains("METRIC\nT1C0.300000\nT2C0.500000\n%"), "{pth}");
        assert!(pth.contains("X3.000000Y-4.000000\n"));
        assert!(
            pth.contains("X10.000000Y-1.250000G85X10.000000Y-0.750000"),
            "{pth}"
        );
        assert!(file(&board(), "drill-npth.drl").contains("NonPlated,1,3,NPTH"));
        assert!(file(&board(), "drill-pth-L1-L2.drl").contains("Plated,1,2,Blind"));
    }
    #[test]
    fn each_layer_gets_its_own_fill() {
        let mut p = board();
        for z in p.board.as_mut().unwrap().zones.values_mut() {
            let poly = |a| Poly {
                outer: square(a, 18.0),
                holes: vec![],
            };
            z.layers = vec![F_CU, B_CU];
            z.fill = [(F_CU, vec![poly(2.5)]), (B_CU, vec![poly(3.5)])].into();
        }
        let (top, bottom) = (file(&p, "copper-L1.gbr"), file(&p, "copper-L3.gbr"));
        let (f, b) = ("X2500000Y-2500000D02*", "X3500000Y-3500000D02*");
        assert!(top.contains(f) && !top.contains(b));
        assert!(bottom.contains(b) && !bottom.contains(f));
        // Inner layer: only the pads with a hole, the one on the turned part as a region.
        let inner = file(&p, "copper-L2.gbr");
        assert!(inner.contains("O,1.000000X2.000000*%") && !inner.contains("%ADD12R"));
        assert_eq!(inner.matches("G36*").count(), 1);
    }
    #[test]
    fn paste_is_smd_only() {
        // Of the three pads only the one without a hole; the back one is a region because it is rotated 45 degrees.
        let (top, bottom) = (
            file(&board(), "paste-top.gbr"),
            file(&board(), "paste-bottom.gbr"),
        );
        assert!(top.contains("TF.FileFunction,Paste,Top*") && bottom.contains("Paste,Bot*"));
        assert_eq!(
            (top.matches("D03*").count(), top.matches("G36*").count()),
            (1, 0)
        );
        assert!(top.contains("R,1.000000X2.000000*%"));
        assert_eq!(
            (
                bottom.matches("D03*").count(),
                bottom.matches("G36*").count()
            ),
            (0, 1)
        );
    }
    #[test]
    fn silk_text_faces_its_side_and_clears_pads() {
        let l = |mirror| font::strokes("L", Pt::default(), Nm(6_000_000), Angle(0), mirror);
        let line = |a: (f64, f64), b: (f64, f64)| Seg::Line {
            a: Pt::mm(a.0, a.1),
            b: Pt::mm(b.0, b.1),
        };
        assert_eq!(
            l(false),
            [line((-2., -3.), (-2., 3.)), line((-2., 3.), (2., 3.))]
        );
        assert_eq!(
            l(true),
            [line((2., -3.), (2., 3.)), line((2., 3.), (-2., 3.))]
        );
        assert_eq!(
            font::strokes("\u{6f22}", Pt::default(), Nm(6), Angle(0), false).len(),
            4
        );
        for name in ["silk-top.gbr", "silk-bottom.gbr"] {
            let silk = file(&board(), name);
            let clear = silk.find("%LPC*%").unwrap();
            assert!(silk[..clear].contains("D01*") && silk[clear..].contains("D03*"));
        }
        let mut p = board();
        let f = p
            .board
            .as_mut()
            .unwrap()
            .footprints
            .get_mut(&FootprintId(1))
            .unwrap();
        f.rot = Angle(180_000);
        let text = Drawing {
            layer: F_SILK,
            width: Nm(0),
            kind: DrawingKind::Text {
                at: Pt::mm(1.0, 0.0),
                text: "A".into(),
                height: Nm::mm(1.0),
                rot: Angle(0),
            },
        };
        let DrawingKind::Text { at, rot, .. } = moved(&text, f).kind else {
            panic!()
        };
        assert_eq!((at, rot), (Pt::mm(9.0, 5.0), Angle(0)));
    }
    #[test]
    fn stale_zone_is_an_error() {
        let mut p = board();
        for z in p.board.as_mut().unwrap().zones.values_mut() {
            z.filled_at = None;
        }
        assert!(gerbers(&p).is_err());
        assert!(gerbers(&Project::default()).is_err());
    }
    #[test]
    fn csv_groups_sorts_and_escapes() {
        let mut p = board();
        assert!(pick_place_csv(&p).ends_with(
            "U2,,,10.000000,-5.000000,90,top\r\nU10,,,10.000000,-5.000000,225,bottom\r\n"
        ));
        p.parts.insert(
            PartId(1),
            Part {
                name: "R, \"thin\"".into(),
                ..Default::default()
            },
        );
        let mut sheet = Sheet::default();
        for (i, (d, v)) in [("R10", "1k"), ("R2", "1k"), ("R3", "=1+1")]
            .into_iter()
            .enumerate()
        {
            let fields = [("value".to_string(), v.to_string())].into();
            sheet.symbols.insert(
                SymbolId(i as u128),
                Symbol {
                    unit: 0,
                    part: PartId(1),
                    designator: d.into(),
                    at: Pt::default(),
                    rot: Angle(0),
                    mirror: false,
                    fields,
                    spice_override: None,
                },
            );
        }
        p.sheets.insert(SheetId(1), sheet);
        let bom = bom_csv(&p);
        assert!(bom.contains("\"R2,R10\",2,1k,"), "{bom}");
        assert!(bom.contains("R3,1,'=1+1,"), "{bom}");
    }
    #[test]
    fn letters_have_their_own_strokes() {
        let one = |c: char| {
            font::strokes(
                &c.to_string(),
                Pt::default(),
                Nm(6_000_000),
                Angle(0),
                false,
            )
        };
        let all: Vec<char> = ('a'..='z')
            .chain('A'..='Z')
            .chain('0'..='9')
            .chain("ŞşİıĞğÇçÖöÜüµΩ°±≤≥×→Δ".chars())
            .chain(('!'..='~').filter(char::is_ascii_punctuation))
            .collect();
        let unknown = one('\u{6f22}');
        for (i, c) in all.iter().enumerate() {
            assert!(!one(*c).is_empty() && one(*c) != unknown, "{c}");
            for d in &all[..i] {
                assert_ne!(one(*c), one(*d), "{c} {d}");
            }
        }
        // The mark is added to the letter: the cedilla below, the dots above.
        let ys = |c| {
            let ends = one(c).into_iter().flat_map(|s| match s {
                Seg::Line { a, b } | Seg::Arc { a, b, .. } => [a.y, b.y],
            });
            let v: Vec<Nm> = ends.collect();
            (*v.iter().min().unwrap(), *v.iter().max().unwrap())
        };
        assert_eq!(ys('S'), (Nm::mm(-3.0), Nm::mm(3.0)));
        assert_eq!(ys('Ş'), (Nm::mm(-3.0), Nm::mm(5.0)));
        assert_eq!(ys('Ü'), (Nm::mm(-6.0), Nm::mm(3.0)));
        assert_eq!(ys('ı'), (Nm::mm(-1.0), Nm::mm(3.0)));
        assert_eq!(ys('i'), (Nm::mm(-4.0), Nm::mm(3.0)));
    }
    /// One pad of 2 x 1 mm per part.
    fn labels(parts: &[(f64, f64, i32, bool)]) -> Vec<(f64, f64)> {
        let mut b = board().board.unwrap();
        let mut f = b.footprints.pop_first().unwrap().1;
        f.footprint.pads.truncate(1);
        f.footprint.pads[0].at = Pt::default();
        b.footprints.clear();
        for (i, (x, y, rot, back)) in (1..).zip(parts) {
            let f = Placed {
                at: Pt::mm(*x, *y),
                rot: Angle(*rot),
                back: *back,
                ..f.clone()
            };
            b.footprints.insert(FootprintId(i), f);
        }
        let to = |p: Pt| (p.x.to_mm(), p.y.to_mm());
        designators(&b).into_iter().map(|(_, p)| to(p)).collect()
    }
    #[test]
    fn designators_find_a_free_place() {
        // Above by default; the pad is half a millimetre high, the text needs 0.6.
        assert_eq!(labels(&[(10., 10., 0, false)]), [(10., 8.5)]);
        // Turned by 90 degrees the part is higher.
        assert_eq!(labels(&[(10., 10., 90_000, false)]), [(10., 8.)]);
        // The board edge is above, so below.
        assert_eq!(labels(&[(10., 1., 0, false)]), [(10., 2.5)]);
        // The lower part cannot use the place above it, which the upper part covers.
        let two = labels(&[(10., 10., 0, false), (10., 11.3, 0, false)]);
        assert_eq!(two, [(10., 8.5), (10., 12.8)]);
        // Parts between two others: the designator of the first is in the way of the second.
        let row = labels(&[(10., 10., 0, false), (10., 7., 0, false)]);
        assert_eq!(row, [(10., 8.5), (10., 5.5)]);
        let shared = labels(&[(10., 7., 0, false), (10., 10., 0, false)]);
        assert_eq!(shared, [(10., 5.5), (10., 8.5)]);
        // The other side is not in the way.
        let both = labels(&[(10., 10., 0, false), (10., 11.3, 0, true)]);
        assert_eq!(both[1], (10., 9.8));
        // No free place on a full board: still a place, and on the board.
        let full: Vec<_> = (0..100)
            .map(|i| {
                (
                    f64::from(i % 10) * 2.0 + 1.0,
                    f64::from(i / 10) * 2.0 + 1.0,
                    0,
                    false,
                )
            })
            .collect();
        let all = labels(&full);
        assert_eq!(all.len(), 100);
        assert!(
            all.iter()
                .all(|(x, y)| *x > 0. && *x < 20. && *y > 0. && *y < 20.)
        );
    }
    /// One footprint with these pads on the board of the other tests.
    fn with_pads(pads: Vec<Pad>) -> Project {
        let mut p = board();
        let b = p.board.as_mut().unwrap();
        let mut f = b.footprints.values().next().unwrap().clone();
        b.zones.clear();
        b.vias.clear();
        b.tracks.clear();
        (f.rot, f.back) = (Angle(0), false);
        f.footprint.pads = pads;
        b.footprints = [(FootprintId(1), f)].into();
        p
    }
    fn pad(shape: PadShape, size: f64, layers: &[LayerId]) -> Pad {
        Pad {
            margin: Default::default(),
            number: "1".into(),
            at: Pt::default(),
            rot: Angle(0),
            size: Pt::mm(size, size),
            shape,
            drill: None,
            layers: layers.to_vec(),
        }
    }
    #[test]
    fn a_covered_hole_has_no_copper_and_listed_paste_stays() {
        let all = [F_CU, B_CU, F_MASK, B_MASK, F_PASTE];
        let hole = |shape, size, plated| Pad {
            drill: Some(Drill {
                size: Pt::mm(3.2, 3.2),
                plated,
            }),
            ..pad(shape, size, &all)
        };
        let ring = PadShape::Polygon(square(-1.0, 1.0));
        let p = with_pads(vec![
            hole(PadShape::Round, 3.2, false),
            hole(ring, 2.0, false),
            hole(PadShape::Rect, 3.2, false),
            hole(PadShape::Round, 4.0, false),
            hole(PadShape::Round, 3.2, true),
        ]);
        let art = art(&p).unwrap();
        let on = |l| -> Vec<usize> {
            let all = features(&art, &BTreeSet::new(), l).unwrap();
            let pads = all.iter().filter_map(|f| match f.owner {
                features::Owner::Pin(_, i) => Some(i),
                _ => None,
            });
            pads.collect()
        };
        // The corners of a square reach out of a round hole.
        for l in [F_CU, LayerId(1), B_CU] {
            assert_eq!(on(l), [2, 3, 4], "{l:?}");
        }
        for l in [F_MASK, F_PASTE] {
            assert_eq!(on(l), [0, 1, 2, 3, 4], "{l:?}");
        }
        let points = ipc356(&p).unwrap();
        assert_eq!(points.lines().filter(|l| l.starts_with("367")).count(), 2);
    }
    #[test]
    fn a_shrunk_polygon_keeps_every_piece_and_hole() {
        let area = |pad: &Pad, l| -> f64 {
            let all = common::opening(pad, l);
            all.iter()
                .map(|q| super::area(&common::outline(q)) as f64 / 2e12)
                .sum()
        };
        let neck = [
            (-0.9, -0.4),
            (-0.2, -0.4),
            (-0.2, -0.05),
            (0.2, -0.05),
            (0.2, -0.4),
            (0.9, -0.4),
            (0.9, 0.4),
            (0.2, 0.4),
            (0.2, 0.05),
            (-0.2, 0.05),
            (-0.2, 0.4),
            (-0.9, 0.4),
        ];
        let neck = PadShape::Polygon(neck.map(|(x, y)| Pt::mm(x, y)).into());
        let mut q = pad(neck, 1.8, &[F_CU, F_MASK, F_PASTE]);
        q.margin.mask = Nm::mm(-0.1);
        assert_eq!(common::opening(&q, F_MASK).len(), 2);
        // Two boxes of 0.5 x 0.6 mm; each bulges a little into the neck.
        assert!((area(&q, F_MASK) - 0.6).abs() < 0.005);
        // The share is that of the width and of the height.
        q.margin.paste_ratio = -0.1;
        assert!((area(&q, F_PASTE) - area(&q, F_CU) * 0.64).abs() < 1e-6);
        q.margin.paste_ratio = -0.5;
        assert!(common::opening(&q, F_PASTE).is_empty());
        let frame = Poly {
            outer: square(-1.0, 1.0),
            holes: vec![square(-0.5, 0.5)],
        };
        q.shape = PadShape::Polygon(common::bridged(&frame).unwrap());
        assert!((area(&q, F_MASK) - (1.8 * 1.8 - 1.2 * 1.2)).abs() < 0.01);
    }
}
