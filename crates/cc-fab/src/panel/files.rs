//! The files of a panel: the plan as one board, plotted like any other.
use super::*;
use crate::bom::pick_place_csv;
use crate::layers::{drawing, size_lines};
use crate::pdf::{Paint, Pdf, Style};
use crate::sheet::{DIM, INK, Label, Page, fit, paper, print, ratio, usual};
use crate::{Plot, bom, check_fills, plots};

type Files = Vec<(String, Vec<u8>)>;

/// The boards of the plan as one board: every item once per copy, texts already drawn.
fn repeat(art: &Art, plan: &Plan) -> Board {
    let b = art.b;
    let mut out = Board {
        layers: b.layers.clone(),
        ..Default::default()
    };
    let mut n = 0;
    let mut id = || {
        n += 1;
        n
    };
    let own: BTreeSet<LayerId> = b.drawings.values().map(|d| d.layer).collect();
    let always = [F_MASK, B_MASK, F_SILK, B_SILK, F_PASTE, B_PASTE];
    // Lines on other layers are printed only if the board itself has drawings there.
    let shown = |d: &&Drawing| {
        d.layer != EDGE
            && (own.contains(&d.layer)
                || always.contains(&d.layer)
                || art.copper.contains(&d.layer))
    };
    for (i, s) in (1..).zip(&plan.spots) {
        let frame = Placed {
            symbol: None,
            designator: String::new(),
            footprint: Footprint::default(),
            at: s.by,
            rot: s.rot(),
            back: false,
            locked: false,
            not_fitted: false,
            value: String::new(),
            nets: BTreeMap::new(),
        };
        for d in art.drawings.iter().filter(shown) {
            out.drawings.insert(ShapeId(id()), crate::moved(d, &frame));
        }
        for f in b.footprints.values() {
            let mut f = f.clone();
            f.footprint.drawings.clear();
            f.designator = format!("{}_{i}", f.designator);
            f.at = s.to(f.at);
            f.rot = Angle((f.rot.0 + s.rot().0).rem_euclid(360_000));
            out.footprints.insert(FootprintId(id()), f);
        }
        for t in b.tracks.values() {
            let seg = match &t.seg {
                Seg::Line { a, b } => Seg::Line {
                    a: s.to(*a),
                    b: s.to(*b),
                },
                Seg::Arc { a, mid, b } => Seg::Arc {
                    a: s.to(*a),
                    mid: s.to(*mid),
                    b: s.to(*b),
                },
            };
            out.tracks.insert(TrackId(id()), Track { seg, ..t.clone() });
        }
        for v in b.vias.values() {
            out.vias.insert(
                ViaId(id()),
                Via {
                    at: s.to(v.at),
                    ..v.clone()
                },
            );
        }
        for z in b.zones.values().filter(|z| !z.keepout) {
            let poly = |q: &Poly| Poly {
                outer: s.ring(&q.outer),
                holes: q.holes.iter().map(|h| s.ring(h)).collect(),
            };
            let fill = z
                .fill
                .iter()
                .map(|(l, all)| (*l, all.iter().map(poly).collect()));
            let zone = Zone {
                outline: s.ring(&z.outline),
                fill: fill.collect(),
                ..z.clone()
            };
            out.zones.insert(ZoneId(id()), zone);
        }
    }
    for c in &plan.fiducials {
        for (layer, r) in [
            (F_CU, FIDUCIAL),
            (B_CU, FIDUCIAL),
            (F_MASK, FIDUCIAL_MASK),
            (B_MASK, FIDUCIAL_MASK),
        ] {
            let kind = DrawingKind::Circle { c: *c, r };
            out.drawings.insert(
                ShapeId(id()),
                Drawing {
                    layer,
                    width: Nm(0),
                    kind,
                },
            );
        }
    }
    for d in plan.text.iter().cloned().flat_map(crate::draw_text) {
        out.drawings.insert(ShapeId(id()), d);
    }
    let hole = |(c, d): &(Pt, Nm)| Pad {
        number: String::new(),
        at: *c,
        rot: Angle(0),
        size: Pt { x: *d, y: *d },
        shape: PadShape::Round,
        drill: Some(Drill {
            size: Pt { x: *d, y: *d },
            plated: false,
        }),
        layers: Vec::new(),
        margin: PadMargin::default(),
    };
    let holes = Placed {
        symbol: None,
        designator: String::new(),
        footprint: Footprint {
            name: "Panel".into(),
            pads: plan.holes.iter().map(hole).collect(),
            ..Default::default()
        },
        at: Pt::default(),
        rot: Angle(0),
        back: false,
        locked: false,
        not_fitted: false,
        value: String::new(),
        nets: BTreeMap::new(),
    };
    out.footprints.insert(FootprintId(id()), holes);
    out
}

/// The files of the panel, by folder: `gerber`, `assembly` and `docs`. The plan tells what speaks against sending them.
pub fn panel_files(p: &Project) -> Result<(Plan, Files), String> {
    let whole = art(p)?;
    check_fills(whole.b)?;
    let (own, one) = copy(&whole, &not_fitted(p))?;
    let plan = plan(p, &wanted(p)?, &one)?;
    let single = Art {
        b: &own.board,
        copper: whole.copper,
        drawings: own.drawings,
        edges: whole.edges,
    };
    let board = repeat(&single, &plan);
    let edge = |q: &Poly| Drawing {
        layer: EDGE,
        width: Nm(0),
        kind: DrawingKind::Poly(q.clone()),
    };
    let all = Art {
        b: &board,
        copper: single.copper.clone(),
        drawings: board.drawings.values().cloned().collect(),
        edges: plan.material.iter().map(edge).collect(),
    };
    let plots = plots(&all, &not_fitted(p))?;
    let mut files: Files = plots
        .into_iter()
        .map(|(n, b)| (format!("gerber/{n}"), b))
        .collect();
    if !plan.score.is_empty() {
        let mut plot = Plot::default();
        for (a, b) in &plan.score {
            plot.stroke(&Seg::Line { a: *a, b: *b }, Nm(0));
        }
        files.push(("gerber/v-score.gbr".into(), plot.finish("Vcut", false)));
    }
    let mut list = bom(p, &[])?;
    for l in &mut list.lines {
        let all = l.designators.iter();
        l.designators = all
            .flat_map(|d| (1..=plan.spots.len()).map(move |i| format!("{d}_{i}")))
            .collect();
    }
    files.push(("assembly/bom-panel.csv".into(), list.csv().into_bytes()));
    let page = page(&plan, &all);
    files.push(("docs/panel.pdf".into(), print(p, &[page])?));
    let whole = Project {
        board: Some(board),
        ..p.clone()
    };
    files.push((
        "assembly/pick-and-place-panel.csv".into(),
        pick_place_csv(&whole).into_bytes(),
    ));
    Ok((plan, files))
}
fn page<'a>(plan: &'a Plan, art: &'a Art) -> Page<'a> {
    let (name, size) = paper("");
    let (lo, hi) = (plan.lo(), plan.hi());
    let v = fit(size, (lo, hi), false, true, usual);
    let pen = |w, ink| Paint {
        line: Some((w, ink)),
        fill: None,
    };
    let draw = move |pdf: &mut Pdf| {
        for (ring, back) in &plan.parts {
            let ring: Vec<_> = ring.iter().map(|q| v.at(*q)).collect();
            pdf.rings(
                [&ring],
                pen(
                    0.08,
                    if *back {
                        (200, 204, 212)
                    } else {
                        (150, 156, 168)
                    },
                ),
            );
        }
        for d in &art.edges {
            drawing(pdf, v, d, INK, true);
        }
        for (a, b) in &plan.score {
            pdf.line(&[v.at(*a), v.at(*b)], 0.25, (200, 40, 40));
        }
        for (c, d) in &plan.holes {
            pdf.circle(v.at(*c), v.len(*d) / 2.0, pen(0.1, INK));
        }
        for c in &plan.fiducials {
            let solid = Paint {
                line: None,
                fill: Some((190, 120, 20)),
            };
            pdf.circle(v.at(*c), v.len(FIDUCIAL), solid);
            pdf.circle(v.at(*c), v.len(FIDUCIAL_MASK), pen(0.1, DIM));
        }
        if let Some(d) = &plan.text {
            for d in crate::draw_text(d.clone()) {
                drawing(pdf, v, &d, DIM, false);
            }
        }
        size_lines(pdf, v, (lo, hi), 3.0);
        for (i, (s, ring)) in plan.spots.iter().zip(&plan.boards).enumerate() {
            let Some(b) = bounds(ring.iter()) else {
                continue;
            };
            if i == 0 {
                size_lines(pdf, v, b, -4.0);
            }
            let (a, c) = (v.at(b.0), v.at(b.1));
            let at = ((a.0 + c.0) / 2.0, (a.1 + c.1) / 2.0);
            let cap = ((c.0 - a.0).min(c.1 - a.1) * 0.3).min(8.0);
            let rot = if s.turned { 180.0 } else { 0.0 };
            pdf.text(
                at,
                &format!("{}", i + 1),
                Style {
                    rot,
                    ..Style::new(cap, DIM).bold().anchor(0, 0)
                },
            );
        }
        let small = Style::new(2.6, INK).anchor(-1, 0);
        for (i, (k, t)) in notes(plan).iter().enumerate() {
            let y = size.1 - 45.0 + 4.0 * i as f64;
            pdf.text(
                (14.0, y),
                k,
                Style {
                    color: DIM,
                    ..small
                },
            );
            pdf.text((42.0, y), t, small);
        }
    };
    Page {
        size,
        label: Label {
            name: "Panel, seen from the top".into(),
            scale: ratio(v.scale),
            paper: name,
        },
        draw: Box::new(draw),
    }
}
/// The panel in words, for its drawing.
fn notes(plan: &Plan) -> Vec<(&'static str, String)> {
    let p = &plan.panel;
    let turned = if p.turn {
        ", every second one turned by 180 degrees"
    } else {
        ""
    };
    let step = plan.board + Pt { x: p.gap, y: p.gap };
    let r = p.rails;
    let rail = |(n, v): (&str, Nm)| (v.0 > 0).then(|| format!("{n} {}", length(v)));
    let rails: Vec<String> = SIDES
        .into_iter()
        .zip([r.top, r.bottom, r.left, r.right])
        .filter_map(rail)
        .collect();
    let mut out = vec![
        (
            "Boards",
            format!("{} x {}, columns by rows{turned}", p.columns, p.rows),
        ),
        (
            "Pitch",
            format!(
                "{} x {}, gap {}",
                length(step.x),
                length(step.y),
                length(p.gap)
            ),
        ),
        (
            "Rails",
            if rails.is_empty() {
                "none".into()
            } else {
                rails.join(", ")
            },
        ),
    ];
    let t = p.tabs;
    out.push((
        "Separation",
        match p.separation {
            Separation::VScore => {
                "V-score, red lines, one third of the thickness from each side".into()
            }
            Separation::Tabs => format!(
                "{} tabs of {}, holes {} every {}",
                plan.tabs,
                length(t.width),
                length(t.hole),
                length(t.pitch)
            ),
        },
    ));
    if p.tooling.0 > 0 {
        out.push((
            "Tooling holes",
            format!("{}, not plated", length(p.tooling)),
        ));
    }
    if !plan.fiducials.is_empty() {
        out.push((
            "Fiducials",
            format!(
                "{} on each side, copper {}, mask opening {}",
                plan.fiducials.len(),
                length(Nm(2 * FIDUCIAL.0)),
                length(Nm(2 * FIDUCIAL_MASK.0))
            ),
        ));
    }
    out.push((
        "Use",
        format!("{:.0} % of the panel is board", plan.used * 100.0),
    ));
    out
}
