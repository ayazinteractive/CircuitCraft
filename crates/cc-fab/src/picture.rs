//! Pictures of a sheet or a board for looking at while working: no paper, with a ruler in millimetres along the edges.
use crate::bom::not_fitted;
use crate::common::{HEIGHT, bounds, designators, outline, trace};
use crate::layers::{body, color, corners, drawing, layer, on_board, white_holes};
use crate::pdf::{CAP, P, Paint, Pdf, Rgb, Style, width};
use crate::sheet::{DIM, INK, NOT_FITTED, View};
use crate::{art, draw_text, is_fitted, opens, schematic};
use cc_geom::place;
use cc_model::*;

/// Longest side of the drawing, in the units of the picture.
const SIDE: f64 = 240.0;
const RULER: f64 = 8.0;
const OPEN: Rgb = (215, 0, 160);
const WHITE: Rgb = (255, 255, 255);

/// What is drawn on top, and which part is shown.
#[derive(Clone, Debug, Default)]
pub struct Shot {
    /// Two corners of the part to show; everything if left out.
    pub region: Option<(Pt, Pt)>,
    /// Numbered from 1 in the picture.
    pub marks: Vec<Pt>,
    /// Connections that are still to be routed.
    pub open: Vec<(Pt, Pt)>,
}
fn paint(line: Option<(f64, Rgb)>, fill: Option<Rgb>) -> Paint {
    Paint { line, fill }
}
/// Draws `inside` in a window around `all`, then the marks and the ruler.
fn window(all: (Pt, Pt), mirror: bool, shot: &Shot, inside: impl FnOnce(&mut Pdf, View)) -> String {
    let (lo, hi) = match shot.region {
        Some((a, b)) => (
            Pt {
                x: a.x.min(b.x),
                y: a.y.min(b.y),
            },
            Pt {
                x: a.x.max(b.x),
                y: a.y.max(b.y),
            },
        ),
        None => {
            let r = Pt::new(1_000_000, 1_000_000);
            (all.0 - r, all.1 + r)
        }
    };
    let real = (
        (hi.x - lo.x).to_mm().max(0.1),
        (hi.y - lo.y).to_mm().max(0.1),
    );
    let scale = SIDE / real.0.max(real.1);
    let size = (real.0 * scale + 2.0 * RULER, real.1 * scale + 2.0 * RULER);
    let v = View::window((lo, hi), scale, mirror, size);
    let mut pdf = Pdf::svg(size);
    pdf.rect((0.0, 0.0), size, paint(None, Some(WHITE)));
    inside(&mut pdf, v);
    for (a, b) in &shot.open {
        pdf.line(&[v.at(*a), v.at(*b)], 0.45, OPEN);
        for q in [a, b] {
            pdf.circle(v.at(*q), 0.9, paint(None, Some(OPEN)));
        }
    }
    for (i, q) in (1..).zip(&shot.marks) {
        let (x, y) = v.at(*q);
        pdf.circle((x, y), 3.0, paint(Some((0.6, NOT_FITTED)), None));
        let style = Style::new(5.0, NOT_FITTED).anchor(-1, 1);
        pdf.text((x + 2.6, y - 2.0), &format!("{i}"), style);
    }
    // The strip of the ruler covers what the drawing left there.
    let (w, h) = size;
    for (a, b) in [
        ((0.0, 0.0), (w, RULER)),
        ((0.0, h - RULER), size),
        ((0.0, 0.0), (RULER, h)),
        ((w - RULER, 0.0), size),
    ] {
        pdf.rect(a, b, paint(None, Some((240, 242, 245))));
    }
    let steps = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0];
    let step = steps.into_iter().find(|s| real.0.max(real.1) / s <= 14.0);
    let step = step.unwrap_or(200.0);
    let text = |mm: f64| format!("{}", (mm * 10.0).round() / 10.0);
    let style = Style::new(3.6, INK).anchor(0, 0);
    let ticks = |lo: Nm, hi: Nm| {
        let first = (lo.to_mm() / step).ceil() as i64;
        let last = (hi.to_mm() / step).floor() as i64;
        (first..=last).take(40).map(move |i| i as f64 * step)
    };
    let nm = |mm: f64| (mm * 1e6).round() as i64;
    for x in ticks(lo.x, hi.x) {
        let at = v.at(Pt::new(nm(x), lo.y.0)).0;
        pdf.line(&[(at, RULER - 1.5), (at, RULER)], 0.3, DIM);
        pdf.text((at, RULER / 2.0 - 0.5), &text(x), style);
    }
    for y in ticks(lo.y, hi.y) {
        let at = v.at(Pt::new(lo.x.0, nm(y))).1;
        pdf.line(&[(RULER - 1.5, at), (RULER, at)], 0.3, DIM);
        let turned = Style { rot: 90.0, ..style };
        pdf.text((RULER / 2.0 - 0.5, at), &text(y), turned);
    }
    pdf.into_svg()
}
/// One sheet of the schematic as SVG.
pub fn sheet_svg(p: &Project, id: SheetId, shot: &Shot) -> Result<String, String> {
    let sheet = p.sheets.get(&id).ok_or("no such sheet")?;
    let (all, draw) = schematic::window(p, sheet);
    Ok(window(all, false, shot, |pdf, v| draw(pdf, v)))
}
/// The board as SVG, `layers` on top of each other. From below when `back` is set. Pours are pale, so that the tracks
/// show; pads carry their net when there is room.
pub fn board_svg(
    p: &Project,
    layers: &[LayerId],
    back: bool,
    shot: &Shot,
) -> Result<String, String> {
    let art = art(p)?;
    let b = art.b;
    if let Some(l) = layers
        .iter()
        .find(|l| !b.layers.iter().any(|x| x.id == **l))
    {
        return Err(format!("the board has no layer {}", l.0));
    }
    let mut all: Vec<Pt> = Vec::new();
    for d in &art.edges {
        all.extend(trace(&d.kind).into_iter().flatten());
    }
    for f in b.footprints.values() {
        all.extend(corners(body(f)).map(|q| on_board(f, q)));
    }
    // Dimensions stand beside the board, mostly on a layer nobody asks for.
    let dims: Vec<Drawing> = (b.dimensions.iter().flat_map(|d| &d.drawings))
        .filter_map(|id| b.drawings.get(id).cloned())
        .flat_map(draw_text)
        .collect();
    for d in &dims {
        all.extend(trace(&d.kind).into_iter().flatten());
    }
    let all = bounds(all.iter()).ok_or("the board is empty")?;
    let absent = not_fitted(p);
    // The side that is looked at comes last.
    let mut order: Vec<LayerId> = art
        .copper
        .iter()
        .copied()
        .filter(|l| layers.contains(l))
        .collect();
    if !back {
        order.reverse();
    }
    let others = layers.iter().filter(|l| !art.copper.contains(l));
    Ok(window(all, back, shot, |pdf, v| {
        for l in &order {
            pdf.group(0.75);
            layer(pdf, p, &art, *l, v, 0.3);
            pdf.end_group();
        }
        for l in others {
            let ink = if [F_SILK, B_SILK].contains(l) {
                DIM
            } else {
                color(*l, &art.copper)
            };
            for d in art.drawings.iter().filter(|d| d.layer == *l && *l != EDGE) {
                drawing(pdf, v, d, ink, false);
            }
        }
        for f in b.footprints.values() {
            white_holes(pdf, f, v);
        }
        for d in &art.edges {
            drawing(pdf, v, d, INK, true);
        }
        for d in &dims {
            drawing(pdf, v, d, DIM, false);
        }
        let outer = if back { B_CU } else { F_CU };
        for f in b.footprints.values().filter(|_| order.contains(&outer)) {
            for pad in f
                .footprint
                .pads
                .iter()
                .filter(|d| opens(d, f, outer, &art.copper))
            {
                let Some(net) = f.nets.get(&pad.number) else {
                    continue;
                };
                pad_text(pdf, v, f, pad, &net.0);
            }
        }
        // The silkscreen has them already.
        let silk = if back { B_SILK } else { F_SILK };
        for (id, at) in designators(b)
            .into_iter()
            .filter(|_| !layers.contains(&silk))
        {
            let Some(f) = b.footprints.get(&id).filter(|f| f.back == back) else {
                continue;
            };
            let ink = if is_fitted(f, &absent) {
                INK
            } else {
                NOT_FITTED
            };
            let size = (v.len(HEIGHT) / CAP).clamp(2.6, 6.0);
            pdf.text(
                v.at(at),
                &f.designator,
                Style::new(size, ink).bold().anchor(0, 0),
            );
        }
    }))
}
/// The net in the pad, along its longer side; nothing if it would be too small to read.
fn pad_text(pdf: &mut Pdf, v: View, f: &Placed, pad: &Pad, net: &str) {
    let ring: Vec<P> = outline(pad)
        .into_iter()
        .map(|q| v.at(on_board(f, place(q, pad.at, pad.rot, false))))
        .collect();
    let span = |i: fn(&P) -> f64| {
        let (a, b) = ring
            .iter()
            .map(i)
            .fold((f64::MAX, f64::MIN), |s, x| (s.0.min(x), s.1.max(x)));
        ((a + b) / 2.0, b - a)
    };
    let ((x, w), (y, h)) = (span(|q| q.0), span(|q| q.1));
    let (long, short, rot) = if h > w { (h, w, 90.0) } else { (w, h, 0.0) };
    let size = (short * 0.8)
        .min(long * 0.9 / width(net, false).max(0.1))
        .min(5.0);
    if size >= 1.8 {
        pdf.text(
            (x, y),
            net,
            Style {
                rot,
                ..Style::new(size, WHITE).anchor(0, 0)
            },
        );
    }
}
