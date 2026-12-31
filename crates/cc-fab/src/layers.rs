//! Board pages: single layers and the assembly drawings.
use crate::common::{bounds, designators, outline, trace};
use crate::features::holes;
use crate::pdf::{CAP, P, Paint, Pdf, Rgb, Style, width};
use crate::sheet::{DIM, INK, Label, NOT_FITTED, Page, View, fit, fitted, paper, ratio, usual};
use crate::{Art, HAIRLINE, art, check_fills, is_fitted, not_fitted, opens, span};
use cc_geom::place;
use cc_model::*;

type Draw<'a> = Box<dyn Fn(&mut Pdf, View) + 'a>;
const WHITE: Rgb = (255, 255, 255);
const FAB: [LayerId; 2] = [LayerId(49), LayerId(48)];
pub(crate) const TECHNICAL: [(LayerId, &str); 9] = [
    (F_SILK, "F.Silk"),
    (F_MASK, "F.Mask"),
    (F_PASTE, "F.Paste"),
    (B_PASTE, "B.Paste"),
    (B_MASK, "B.Mask"),
    (B_SILK, "B.Silk"),
    (EDGE, "Edge.Cuts"),
    (FAB[0], "F.Fab"),
    (FAB[1], "B.Fab"),
];

/// The layers a board document shows unless told otherwise: all copper from the top down, mask, silkscreen, paste,
/// and the board edge with the holes.
pub fn board_layers(p: &Project) -> Vec<LayerId> {
    let layers = p.board.iter().flat_map(|b| &b.layers);
    let copper = layers.filter(|l| l.kind == LayerKind::Copper);
    let mut copper: Vec<LayerId> = copper.map(|l| l.id).collect();
    copper.sort();
    copper.dedup();
    copper.extend([F_MASK, B_MASK, F_SILK, B_SILK, F_PASTE, B_PASTE, EDGE]);
    copper
}
pub(crate) fn color(layer: LayerId, copper: &[LayerId]) -> Rgb {
    const INNER: [Rgb; 6] = [
        (140, 110, 0),
        (0, 120, 105),
        (130, 50, 160),
        (75, 120, 20),
        (170, 80, 20),
        (40, 110, 150),
    ];
    match layer {
        F_CU => (190, 50, 45),
        B_CU => (30, 90, 190),
        F_MASK | B_MASK => (30, 110, 60),
        l => match copper.iter().position(|c| *c == l) {
            Some(i) => INNER[i % INNER.len()],
            None => INK,
        },
    }
}
/// Box around the pads and the drawn body of a part, before it is placed.
pub(crate) fn body(f: &Placed) -> (Pt, Pt) {
    let mut all: Vec<Pt> = Vec::new();
    for d in &f.footprint.drawings {
        let shown = [F_SILK, B_SILK, FAB[0], FAB[1]].contains(&d.layer);
        if shown && !matches!(d.kind, DrawingKind::Text { .. }) {
            all.extend(trace(&d.kind).into_iter().flatten());
        }
    }
    for pad in &f.footprint.pads {
        all.extend(
            outline(pad)
                .into_iter()
                .map(|q| place(q, pad.at, pad.rot, false)),
        );
    }
    bounds(all.iter()).unwrap_or_default()
}
pub(crate) fn corners((lo, hi): (Pt, Pt)) -> [Pt; 4] {
    [lo, Pt { x: hi.x, y: lo.y }, hi, Pt { x: lo.x, y: hi.y }]
}
pub(crate) fn on_board(f: &Placed, p: Pt) -> Pt {
    place(p, f.at, f.rot, f.back)
}
pub(crate) fn pages<'a>(p: &'a Project, wanted: &[LayerId]) -> Result<Vec<Page<'a>>, String> {
    let art = std::rc::Rc::new(art(p)?);
    let b = art.b;
    if wanted.iter().any(|l| art.copper.contains(l)) {
        check_fills(b)?;
    }
    let mut all: Vec<Pt> = Vec::new();
    for d in &art.edges {
        all.extend(trace(&d.kind).into_iter().flatten());
    }
    for f in b.footprints.values() {
        all.extend(corners(body(f)).map(|q| on_board(f, q)));
    }
    let around = bounds(all.iter()).unwrap_or_default();
    let (name, size) = paper("");
    let page = |title: String, mirror, above, draw: Draw<'a>| {
        let view = fit(size, around, mirror, above, usual);
        Page {
            size,
            label: Label {
                name: title,
                scale: ratio(view.scale),
                paper: name,
            },
            draw: Box::new(move |pdf| draw(pdf, view)),
        }
    };
    let mut out = Vec::new();
    for (back, title) in [
        (false, "Assembly, top side"),
        (true, "Assembly, bottom side"),
    ] {
        let art = art.clone();
        let draw = move |pdf: &mut Pdf, v: View| assembly(pdf, p, &art, back, v, size);
        out.push(page(title.into(), back, false, Box::new(draw)));
    }
    if wanted.len() > 1 {
        let (art, wanted) = (art.clone(), wanted.to_vec());
        let draw = move |pdf: &mut Pdf, v: View| overlay(pdf, p, &art, &wanted, v);
        out.push(page("All layers".into(), false, false, Box::new(draw)));
    }
    for &l in wanted {
        let own = b.layers.iter().find(|x| x.id == l).map(|x| x.name.as_str());
        let usual = TECHNICAL.iter().find(|t| t.0 == l).map(|t| t.1);
        let drawn = art.drawings.iter().any(|d| d.layer == l);
        let name = match own.or(usual) {
            Some(n) => n.to_owned(),
            None if drawn => format!("{}", l.0),
            None => return Err(format!("the board has no layer {}", l.0)),
        };
        let art = art.clone();
        if l == EDGE {
            // Fails here rather than while drawing.
            holes(b, &art.copper)?;
            let draw = move |pdf: &mut Pdf, v: View| drills(pdf, &art, v, size);
            let title = "Board edge and drill drawing".into();
            out.push(page(title, false, true, Box::new(draw)));
            continue;
        }
        let draw = move |pdf: &mut Pdf, v: View| layer(pdf, p, &art, l, v, 1.0);
        let title = format!("Layer {name}, seen from the top");
        out.push(page(title, false, false, Box::new(draw)));
    }
    out.push(crate::fabrication::page(p));
    Ok(out)
}
fn line(width: f64, color: Rgb) -> Paint {
    Paint {
        line: Some((width, color)),
        fill: None,
    }
}
fn fill(color: Rgb) -> Paint {
    Paint {
        line: None,
        fill: Some(color),
    }
}
fn stroke(pdf: &mut Pdf, v: View, s: &Seg, w: Nm, color: Rgb) {
    let w = v.len(if w.0 > 0 { w } else { HAIRLINE }).max(0.05);
    match s {
        Seg::Line { a, b } => pdf.line(&[v.at(*a), v.at(*b)], w, color),
        Seg::Arc { a, mid, b } => pdf.arc(v.at(*a), v.at(*mid), v.at(*b), w, color),
    }
}
pub(crate) fn drawing(pdf: &mut Pdf, v: View, d: &Drawing, color: Rgb, edge: bool) {
    let w = v
        .len(if d.width.0 > 0 { d.width } else { HAIRLINE })
        .max(0.05);
    let paint = if edge || d.width.0 > 0 {
        line(w, color)
    } else {
        fill(color)
    };
    match &d.kind {
        DrawingKind::Seg(s) => stroke(pdf, v, s, d.width, color),
        DrawingKind::Circle { c, r } => pdf.circle(v.at(*c), v.len(*r), paint),
        DrawingKind::Poly(q) => {
            let fill = (!edge).then_some(color);
            pdf.rings(&rings(q, v), Paint { fill, ..paint });
        }
        // `art` has turned text into lines.
        DrawingKind::Text { .. } => {}
    }
}
fn rings(q: &Poly, v: View) -> Vec<Vec<P>> {
    let ring = |r: &Vec<Pt>| r.iter().map(|q| v.at(*q)).collect();
    std::iter::once(&q.outer)
        .chain(&q.holes)
        .map(ring)
        .collect()
}
fn pad_ring(f: &Placed, pad: &Pad, v: View) -> Vec<P> {
    let to = |q| v.at(on_board(f, place(q, pad.at, pad.rot, false)));
    outline(pad).into_iter().map(to).collect()
}
/// `pour` is the strength of the pours, 1 for solid.
pub(crate) fn layer(pdf: &mut Pdf, p: &Project, art: &Art, l: LayerId, v: View, pour: f64) {
    let (b, ink) = (art.b, color(l, &art.copper));
    let absent = not_fitted(p);
    let paste = [F_PASTE, B_PASTE].contains(&l);
    let rank = art.copper.iter().position(|c| *c == l);
    let mix = |c: u8| (255.0 - (255.0 - f64::from(c)) * pour).round() as u8;
    let pale = (mix(ink.0), mix(ink.1), mix(ink.2));
    for z in b.zones.values().filter(|z| !z.keepout) {
        for q in z.fill.get(&l).into_iter().flatten() {
            pdf.rings(&rings(q, v), fill(pale));
        }
    }
    for d in art.drawings.iter().filter(|d| d.layer == l && l != EDGE) {
        drawing(pdf, v, d, ink, false);
    }
    for t in b.tracks.values().filter(|t| t.layer == l) {
        stroke(pdf, v, &t.seg, t.width, ink);
    }
    let pads = |pdf: &mut Pdf, on: LayerId, color| {
        for f in b
            .footprints
            .values()
            .filter(|f| !paste || is_fitted(f, &absent))
        {
            for pad in &f.footprint.pads {
                if !opens(pad, f, on, &art.copper) {
                    continue;
                }
                for pad in crate::common::opening(pad, on) {
                    pdf.rings([&pad_ring(f, &pad, v)], fill(color));
                }
            }
        }
        for x in b
            .vias
            .values()
            .filter(|x| crate::features::opened(b, x, on))
        {
            pdf.circle(v.at(x.at), v.len(x.size) / 2.0, fill(color));
        }
    };
    match l {
        // Nothing is printed on the openings of the mask.
        F_SILK if pour != OVERLAY => pads(pdf, F_MASK, WHITE),
        B_SILK if pour != OVERLAY => pads(pdf, B_MASK, WHITE),
        _ => pads(pdf, l, ink),
    }
    let reaches = |x: &Via| {
        let span = span(x, &art.copper).ok();
        rank.is_some_and(|i| span.is_some_and(|(a, b)| (a..=b).contains(&i)))
    };
    for x in b.vias.values().filter(|x| reaches(x)) {
        pdf.circle(v.at(x.at), v.len(x.size) / 2.0, fill(ink));
        pdf.circle(v.at(x.at), v.len(x.drill) / 2.0, fill(WHITE));
    }
    if rank.is_some() {
        for f in b.footprints.values() {
            white_holes(pdf, f, v);
        }
    }
    for d in &art.edges {
        drawing(pdf, v, d, INK, true);
    }
}
pub(crate) fn white_holes(pdf: &mut Pdf, f: &Placed, v: View) {
    for pad in &f.footprint.pads {
        let Some(d) = &pad.drill else { continue };
        let (w, h) = (d.size.x, d.size.y);
        let tool = w.min(h);
        let half = Pt::new((w - tool).0 / 2, (h - tool).0 / 2);
        let to = |q| v.at(on_board(f, place(q, pad.at, pad.rot, false)));
        // A line without length and with round ends is a round hole.
        let ends = [to(Pt::default() - half), to(half)];
        pdf.line(&ends, v.len(tool), WHITE);
    }
}
/// Six marks, and their pairs for more kinds of holes.
fn mark(pdf: &mut Pdf, (x, y): P, r: f64, n: usize) {
    let mut one = |n: usize, r: f64| match n {
        0 | 1 => {
            let d = if n == 0 { r } else { 0.0 };
            let e = if n == 0 { 0.0 } else { r * 0.75 };
            pdf.line(&[(x - d - e, y - e), (x + d + e, y + e)], 0.13, INK);
            pdf.line(&[(x + e, y - d - e), (x - e, y + d + e)], 0.13, INK);
        }
        2 => pdf.circle((x, y), r, line(0.13, INK)),
        3 => pdf.rect((x - r, y - r), (x + r, y + r), line(0.13, INK)),
        4 => {
            let ring = vec![(x, y - r), (x + r, y), (x, y + r), (x - r, y)];
            pdf.rings([&ring], line(0.13, INK));
        }
        _ => {
            let ring = vec![(x, y - r), (x + r, y + r * 0.8), (x - r, y + r * 0.8)];
            pdf.rings([&ring], line(0.13, INK));
        }
    };
    one(n % 6, r);
    if n >= 6 {
        one((n / 6 - 1) % 6, r * 0.5);
    }
}
pub(crate) fn length(n: Nm) -> String {
    format!("{} mm", crate::handoff::mm(n))
}
/// Width and height above and left of a box; `out` is how far outside it, in paper millimetres.
pub(crate) fn size_lines(pdf: &mut Pdf, v: View, (lo, hi): (Pt, Pt), out: f64) {
    let ((x0, y0), (x1, y1)) = (v.at(lo), v.at(hi));
    let (x, y) = (x0 - out, y0 - out);
    let style = Style::new(2.6, DIM).anchor(0, 1);
    for (a, b, back, turn) in [
        ((x0, y), (x1, y), (0.0, 2.0), 0.0),
        ((x, y0), (x, y1), (2.0, 0.0), 90.0),
    ] {
        pdf.line(&[a, b], 0.13, DIM);
        for p in [a, b] {
            // A slash on the line and a thin line towards the edge.
            pdf.line(&[(p.0 - 0.8, p.1 + 0.8), (p.0 + 0.8, p.1 - 0.8)], 0.2, DIM);
            pdf.line(
                &[
                    (p.0 - back.0 / 2.0, p.1 - back.1 / 2.0),
                    (p.0 + back.0, p.1 + back.1),
                ],
                0.13,
                DIM,
            );
        }
        let middle = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let (at, n) = if turn == 0.0 {
            ((middle.0, middle.1 - 0.4), hi.x - lo.x)
        } else {
            ((middle.0 - 0.4, middle.1), hi.y - lo.y)
        };
        pdf.text(at, &length(n), Style { rot: turn, ..style });
    }
}
/// The edge with its size, a mark on every hole and the table of the marks.
fn drills(pdf: &mut Pdf, art: &Art, v: View, size: P) {
    let mut edge: Vec<Pt> = Vec::new();
    for d in &art.edges {
        drawing(pdf, v, d, INK, true);
        edge.extend(trace(&d.kind).into_iter().flatten());
    }
    let (lo, hi) = bounds(edge.iter()).unwrap_or_default();
    size_lines(pdf, v, (lo, hi), 3.0);
    let all = holes(art.b, &art.copper).unwrap_or_default();
    let mut kinds = std::collections::BTreeMap::new();
    for h in &all {
        let key = (!h.plated, h.from, h.to, h.tool, h.a != h.b);
        kinds.entry(key).or_insert_with(Vec::new).push(h);
    }
    let (top, rows) = (size.1 - 10.0 - 35.0, 7);
    let small = Style::new(2.6, INK).anchor(-1, 0);
    pdf.text(
        (14.0, top + 3.0),
        "Holes",
        Style {
            size: 3.0,
            ..small.bold()
        },
    );
    if all.is_empty() {
        pdf.text((14.0, top + 8.0), "This board has no holes", small);
    }
    // What the maker does with the vias; the finishes that are on the board, the most frequent first.
    let mut done = std::collections::BTreeMap::new();
    for x in art.b.vias.values() {
        *done.entry(art.b.via(x).words()).or_insert(0) += 1;
    }
    let mut done: Vec<_> = done.into_iter().collect();
    done.sort_by_key(|d| std::cmp::Reverse(d.1));
    let vias: Vec<_> = done.iter().map(|(w, n)| format!("{n} x {w}")).collect();
    if !vias.is_empty() {
        let text = format!("Vias: {}", vias.join("; "));
        pdf.text((32.0, top + 3.0), &text, small);
    }
    for (n, ((bare, from, to, tool, slot), found)) in kinds.iter().enumerate() {
        for h in found {
            let ((ax, ay), (bx, by)) = (v.at(h.a), v.at(h.b));
            let r = (v.len(*tool) / 2.0).clamp(0.6, 1.4);
            mark(pdf, ((ax + bx) / 2.0, (ay + by) / 2.0), r, n);
        }
        let (x, y) = (
            14.0 + 70.0 * (n / rows) as f64,
            top + 8.0 + 4.0 * (n % rows) as f64,
        );
        if n >= 2 * rows {
            continue;
        }
        if n + 1 == 2 * rows && kinds.len() > 2 * rows {
            let more = format!("and {} more kinds, see the drill files", kinds.len() - n);
            pdf.text((x, y), &more, small);
            continue;
        }
        mark(pdf, (x + 1.4, y), 1.2, n);
        pdf.text((x + 5.0, y), &length(*tool), small);
        pdf.text((x + 19.0, y), &format!("{} x", found.len()), small);
        let mut kind = String::from(if *bare { "not plated" } else { "plated" });
        if (*from, *to) != (0, art.copper.len() - 1) {
            kind += &format!(", L{} to L{}", from + 1, to + 1);
        }
        if *slot {
            kind += ", slot";
        }
        pdf.text((x + 31.0, y), &kind, small);
    }
}
/// How strong pours are when all layers lie over each other; white openings would hide the pads below them.
const OVERLAY: f64 = 0.28;
/// Every layer in a group of its own that the reader can show and hide; the top of the board is on top.
fn overlay(pdf: &mut Pdf, p: &Project, art: &Art, wanted: &[LayerId], v: View) {
    let rank = |l: &LayerId| match *l {
        B_SILK => 0,
        B_PASTE => 1,
        B_MASK => 2,
        F_MASK => 200,
        F_PASTE => 201,
        F_SILK => 202,
        EDGE => 203,
        l => art
            .copper
            .iter()
            .position(|c| *c == l)
            .map_or(150, |i| 100 - i),
    };
    let mut all = wanted.to_vec();
    all.sort_by_key(rank);
    all.dedup();
    for l in all {
        let own = art.b.layers.iter().find(|x| x.id == l);
        let usual = TECHNICAL.iter().find(|t| t.0 == l).map(|t| t.1.to_owned());
        let name = own.map(|x| x.name.clone()).or(usual);
        let name = name.unwrap_or(format!("Layer {}", l.0));
        pdf.begin_layer(&name, [F_CU, F_SILK, EDGE].contains(&l));
        if l == EDGE {
            art.edges.iter().for_each(|d| drawing(pdf, v, d, INK, true));
        } else {
            layer(pdf, p, art, l, v, OVERLAY);
        }
        pdf.end_layer();
    }
}
fn assembly(pdf: &mut Pdf, p: &Project, art: &Art, back: bool, v: View, size: P) {
    const PAD: Rgb = (150, 156, 168);
    let absent = not_fitted(p);
    for d in &art.edges {
        drawing(pdf, v, d, INK, true);
    }
    let places: std::collections::BTreeMap<_, _> = designators(art.b).into_iter().collect();
    let mut missing: Vec<&str> = Vec::new();
    let mut count = 0;
    for (id, f) in art.b.footprints.iter().filter(|(_, f)| f.back == back) {
        count += 1;
        for pad in &f.footprint.pads {
            let first = pad.number == "1" || pad.number == "A1";
            let paint = Paint {
                fill: first.then_some((214, 218, 225)),
                ..line(0.1, PAD)
            };
            pdf.rings([&pad_ring(f, pad, v)], paint);
        }
        let area = body(f);
        let fab =
            |d: &&Drawing| FAB.contains(&d.layer) && !matches!(d.kind, DrawingKind::Text { .. });
        let ring = corners(area).map(|q| v.at(on_board(f, q)));
        if f.footprint.drawings.iter().any(|d| fab(&d)) {
            for d in f.footprint.drawings.iter().filter(fab) {
                let d = crate::moved(d, f);
                let thin = Drawing {
                    width: d.width.min(HAIRLINE),
                    ..d
                };
                drawing(pdf, v, &thin, INK, true);
            }
        } else {
            pdf.rings([&ring.to_vec()], line(0.15, INK));
        }
        let mut color = INK;
        if !is_fitted(f, &absent) {
            missing.push(&f.designator);
            color = NOT_FITTED;
            pdf.line(&[ring[0], ring[2]], 0.25, NOT_FITTED);
            pdf.line(&[ring[1], ring[3]], 0.25, NOT_FITTED);
        }
        // In the middle of the part if it is large enough to read there, otherwise beside it.
        let least = |i: fn(&P) -> f64| ring.iter().map(i).fold(f64::MAX, f64::min);
        let most = |i: fn(&P) -> f64| ring.iter().map(i).fold(f64::MIN, f64::max);
        let (x0, x1, y0, y1) = (least(|q| q.0), most(|q| q.0), least(|q| q.1), most(|q| q.1));
        let (w, h) = (x1 - x0, y1 - y0);
        let (long, short) = (w.max(h), w.min(h));
        let cap = (short * 0.6)
            .min(long * 0.8 / width(&f.designator, true).max(0.1) * CAP)
            .min(2.5);
        let beside = v.len(crate::common::HEIGHT);
        let style = |cap: f64| Style::new(cap / CAP, color).bold().anchor(0, 0);
        if cap >= beside && is_fitted(f, &absent) {
            let rot = if h > w * 1.2 { 90.0 } else { 0.0 };
            let at = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            pdf.text(at, &f.designator, Style { rot, ..style(cap) });
        } else if let Some(at) = places.get(id) {
            pdf.text(v.at(*at), &f.designator, style(beside));
        }
    }
    let note = match (count, missing.is_empty()) {
        (0, _) => "No parts on this side".to_owned(),
        (_, true) => "All parts are fitted".to_owned(),
        _ => format!("Crossed out, not fitted: {}", missing.join(", ")),
    };
    let ink = if missing.is_empty() { DIM } else { NOT_FITTED };
    let at = (14.0, size.1 - 13.0);
    fitted(pdf, at, &note, size.0 - 162.0, Style::new(2.8, ink));
}
