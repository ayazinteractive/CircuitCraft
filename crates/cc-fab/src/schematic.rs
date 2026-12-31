//! Schematic pages, drawn as the canvas draws them.
use crate::bom::is_dnp;
use crate::common::bounds;
use crate::pdf::{Paint, Pdf, Rgb, Style, width};
use crate::sheet::{DIM, INK, Label, NOT_FITTED, Page, View, as_placed, fit, paper, ratio, usual};
use cc_geom::{dist, place, strictly_inside};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet};

const GRID: i64 = 1_270_000;
const PIN_TEXT: i64 = GRID * 7 / 10;
/// Space between a label and what it belongs to.
const GAP: i64 = GRID * 3 / 10;
/// Paper size over real size at most: labels then print at seven points.
const LARGEST: f64 = 2.0;
const WIRE: Rgb = (5, 127, 69);
const NET: Rgb = (150, 90, 0);
const FILL: Rgb = (250, 251, 252);
const WARNING: Rgb = (190, 80, 0);
type Area = (Pt, Pt);

/// The root, then each child after its parent, then sheets that nothing refers to.
fn order(p: &Project) -> Vec<&Sheet> {
    let used: BTreeSet<SheetId> = p
        .sheets
        .values()
        .flat_map(|s| s.children.iter().map(|c| c.sheet))
        .collect();
    let tops = p.sheets.keys().filter(|id| !used.contains(id));
    // A stack, so the first to visit is pushed last; the last group is only reached by a cycle.
    let mut open: Vec<SheetId> = p.sheets.keys().rev().copied().collect();
    open.extend(tops.rev());
    open.push(p.root);
    let (mut seen, mut out) = (BTreeSet::new(), Vec::new());
    while let Some(id) = open.pop() {
        let Some(sheet) = p.sheets.get(&id).filter(|_| seen.insert(id)) else {
            continue;
        };
        out.push(sheet);
        open.extend(sheet.children.iter().rev().map(|c| c.sheet));
    }
    out
}
pub(crate) fn pages<'a>(p: &'a Project) -> Vec<Page<'a>> {
    let page = |sheet: &'a Sheet| {
        let (name, size) = paper(&sheet.paper);
        let labels = labels(p, sheet);
        let all = extent(p, sheet).chain(labels.iter().flat_map(|l| [l.area.0, l.area.1]));
        let all: Vec<Pt> = all.collect();
        let around = bounds(all.iter()).unwrap_or_default();
        let framed = paper_size(&sheet.paper).is_some();
        let placed = as_placed(size, around).filter(|_| framed);
        let most = if framed { 1.0 } else { LARGEST };
        let view =
            placed.unwrap_or_else(|| fit(size, around, false, false, |s| usual(s.min(most))));
        let label = Label {
            name: sheet.name.clone(),
            scale: ratio(view.scale),
            paper: name,
        };
        Page {
            size,
            label,
            draw: Box::new(move |pdf| draw(pdf, p, sheet, &labels, view)),
        }
    };
    order(p).into_iter().map(page).collect()
}
/// The box around everything on the sheet, and how to draw it.
pub(crate) fn window<'a>(
    p: &'a Project,
    sheet: &'a Sheet,
) -> ((Pt, Pt), impl Fn(&mut Pdf, View) + 'a) {
    let labels = labels(p, sheet);
    let all = extent(p, sheet).chain(labels.iter().flat_map(|l| [l.area.0, l.area.1]));
    let all: Vec<Pt> = all.collect();
    let around = bounds(all.iter()).unwrap_or_default();
    (around, move |pdf: &mut Pdf, v| {
        draw(pdf, p, sheet, &labels, v);
    })
}
fn points(d: &Drawing) -> Vec<Pt> {
    match &d.kind {
        DrawingKind::Seg(Seg::Line { a, b }) => vec![*a, *b],
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => vec![*a, *mid, *b],
        DrawingKind::Circle { c, r } => {
            let r = Pt { x: *r, y: *r };
            vec![*c - r, *c + r]
        }
        DrawingKind::Poly(q) => q.outer.clone(),
        DrawingKind::Text { at, .. } => vec![*at],
    }
}
fn symbol_box(p: &Project, s: &Symbol) -> Area {
    let part = p.shown_part(s);
    let mut v: Vec<Pt> = part
        .iter()
        .flat_map(|q| &q.drawings)
        .flat_map(points)
        .collect();
    v.extend(part.iter().flat_map(|q| &q.pins).map(|n| n.at));
    v.iter_mut()
        .for_each(|q| *q = place(*q, s.at, s.rot, s.mirror));
    bounds(v.iter()).unwrap_or((s.at, s.at))
}
/// Corners of everything but the labels.
fn extent<'a>(p: &'a Project, sheet: &'a Sheet) -> impl Iterator<Item = Pt> + 'a {
    let r = Pt::new(GAP, GAP);
    let marks = sheet.no_connects.iter().chain(&sheet.junctions);
    let shapes = sheet
        .shapes
        .values()
        .flat_map(|d| match text_box(d, |q| q) {
            Some((a, b)) => vec![a, b],
            None => points(d),
        });
    let boxes = sheet.symbols.values().map(|s| symbol_box(p, s));
    boxes
        .chain(sheet.children.iter().map(|c| (c.at, c.at + c.size)))
        .chain(marks.map(move |q| (*q - r, *q + r)))
        .flat_map(|(a, b)| [a, b])
        .chain(sheet.wires.values().flat_map(|w| w.path.iter().copied()))
        .chain(shapes)
}
/// Points where three or more ends meet, plus junctions placed by hand; and the pins and ports nothing touches.
fn joints(p: &Project, sheet: &Sheet) -> (BTreeSet<Pt>, Vec<Pt>) {
    let mut n: BTreeMap<Pt, usize> = BTreeMap::new();
    let mut ends: Vec<Pt> = sheet
        .children
        .iter()
        .flat_map(|c| c.ports.iter().map(|q| q.1))
        .collect();
    for s in sheet.symbols.values() {
        let part = p.shown_part(s);
        let pins = part.iter().flat_map(|q| &q.pins).filter(|n| !n.hidden);
        // Pins of one part on the same spot are one end.
        let own: BTreeSet<Pt> = pins.map(|n| place(n.at, s.at, s.rot, s.mirror)).collect();
        ends.extend(own);
    }
    for q in &ends {
        *n.entry(*q).or_default() += 1;
    }
    for w in sheet.wires.values() {
        for (i, q) in w.path.iter().enumerate() {
            let end = i == 0 || i + 1 == w.path.len();
            *n.entry(*q).or_default() += if end { 1 } else { 2 };
        }
    }
    let runs = || sheet.wires.values().flat_map(|w| w.path.windows(2));
    // shortcut: ends x wires, needs a spatial index for sheets with thousands of wires
    for (q, c) in &mut n {
        *c += 2 * runs().filter(|s| strictly_inside(*q, s[0], s[1])).count();
    }
    let met = n.iter().filter(|(_, c)| **c >= 3).map(|(q, _)| *q);
    let dots = met.chain(sheet.junctions.iter().copied()).collect();
    ends.retain(|q| n.get(q) == Some(&1) && !sheet.no_connects.contains(q));
    (dots, ends)
}

struct Text {
    at: Pt,
    anchor: (i8, i8),
    text: String,
    /// Text size on the sheet.
    size: i64,
    color: Rgb,
    area: Area,
}
type Spot = (Pt, (i8, i8));
#[derive(Default)]
struct Labeler {
    taken: Vec<Area>,
    out: Vec<Text>,
}
fn overlap(a: Area, b: Area) -> bool {
    a.0.x < b.1.x && b.0.x < a.1.x && a.0.y < b.1.y && b.0.y < a.1.y
}
fn area((at, anchor): Spot, text: &str, size: i64) -> Area {
    let wide = text.lines().map(|l| width(l, false)).fold(0.0, f64::max);
    let (w, h) = (
        (wide * size as f64).ceil() as i64,
        size * text.lines().count() as i64,
    );
    let from = |a: i8, len: i64| (i64::from(a) + 1) * len / 2;
    let a = at - Pt::new(from(anchor.0, w), from(anchor.1, h));
    (a, a + Pt::new(w, h))
}
/// Space of a text that belongs to a drawing.
fn text_box(d: &Drawing, to: impl Fn(Pt) -> Pt) -> Option<Area> {
    let DrawingKind::Text {
        at,
        text,
        height,
        rot,
    } = &d.kind
    else {
        return None;
    };
    let at = to(*at);
    let (_, half) = area((Pt::default(), (0, 0)), text, height.0);
    let half = if upright(*rot) {
        Pt {
            x: half.y,
            y: half.x,
        }
    } else {
        half
    };
    Some((at - half, at + half))
}
impl Labeler {
    /// Takes the first place that touches nothing, otherwise the one that touches the least.
    fn put(&mut self, text: &str, size: i64, color: Rgb, spots: &[Spot]) {
        if text.trim().is_empty() {
            return;
        }
        let hits = |s: &&Spot| {
            let a = area(**s, text, size);
            self.taken.iter().filter(|b| overlap(a, **b)).count()
        };
        // `min_by_key` keeps the first of equals but looks at them all; a free place ends the search.
        let free = spots.iter().find(|s| hits(s) == 0);
        if let Some(s) = free.or_else(|| spots.iter().min_by_key(hits)) {
            let area = area(*s, text, size);
            self.taken.push(area);
            self.out.push(Text {
                at: s.0,
                anchor: s.1,
                text: text.into(),
                size,
                color,
                area,
            });
        }
    }
    fn line(&mut self, a: Pt, b: Pt) {
        // A sloped line would block its whole bounding box, so it is cut into short pieces.
        let n = if a.x == b.x || a.y == b.y {
            1
        } else {
            (dist(a, b) / GAP as f64).ceil().clamp(1.0, 64.0) as i64
        };
        let at = |i: i64| {
            let f = |a: Nm, b: Nm| a.0 + ((b - a).0 as f64 * i as f64 / n as f64).round() as i64;
            Pt::new(f(a.x, b.x), f(a.y, b.y))
        };
        self.taken
            .extend((0..n).filter_map(|i| bounds([at(i), at(i + 1)].iter())));
    }
    fn drawing(&mut self, d: &Drawing, to: impl Fn(Pt) -> Pt) {
        match &d.kind {
            DrawingKind::Seg(Seg::Line { a, b }) => self.line(to(*a), to(*b)),
            DrawingKind::Seg(Seg::Arc { a, mid, b }) => {
                self.line(to(*a), to(*mid));
                self.line(to(*mid), to(*b));
            }
            DrawingKind::Circle { c, r } => {
                let (c, r) = (to(*c), Pt { x: *r, y: *r });
                self.taken.push((c - r, c + r));
            }
            DrawingKind::Poly(q) => {
                for (a, b) in q.outer.iter().zip(q.outer.iter().cycle().skip(1)) {
                    self.line(to(*a), to(*b));
                }
            }
            DrawingKind::Text { .. } => self.taken.extend(text_box(d, to)),
        }
    }
    /// Number beside the pin's line, name inside the body; the other side of the line if the body is busy.
    fn pin(&mut self, part: &Part, y: &Symbol, n: &Pin) {
        if n.hidden {
            return;
        }
        let to = |q: Pt| place(q, y.at, y.rot, y.mirror);
        let tip = to(n.at);
        let inner = part
            .drawings
            .iter()
            .find_map(|d| match &d.kind {
                DrawingKind::Seg(Seg::Line { a, b }) if *a == n.at => Some(to(*b)),
                DrawingKind::Seg(Seg::Line { a, b }) if *b == n.at => Some(to(*a)),
                _ => None,
            })
            .unwrap_or(tip);
        let out = place(Pt::new(GAP, 0), Pt::default(), n.dir, false);
        let out = to(n.at + out) - tip;
        let mid = Pt::new((tip.x.0 + inner.x.0) / 2, (tip.y.0 + inner.y.0) / 2);
        let (dx, dy) = (Pt::new(GAP / 2, 0), Pt::new(0, GAP / 2));
        let (first, second, inside) = if out.x.0.abs() >= out.y.0.abs() {
            let a = if out.x.0 < 0 { (-1, 0) } else { (1, 0) };
            ((mid - dy, (0, 1)), (mid + dy, (0, -1)), a)
        } else {
            let a = if out.y.0 < 0 { (0, -1) } else { (0, 1) };
            ((mid - dx, (1, 0)), (mid + dx, (-1, 0)), a)
        };
        // Nearer to the tip there is more room when the body is drawn close to the pin.
        let shift = Pt::new((tip.x.0 - mid.x.0) / 2, (tip.y.0 - mid.y.0) / 2);
        let near = |s: Spot| (s.0 + shift, s.1);
        let spots = [first, near(first), second, near(second)];
        // Pins on one spot, such as the grounds of a KiCad part, share a label.
        let mut same = part.pins.iter().filter(|m| m.at == n.at && !m.hidden);
        if same.clone().next() != Some(n) {
            return;
        }
        let numbers: Vec<&str> = same.by_ref().take(3).map(|m| m.number.as_str()).collect();
        let more = if same.next().is_some() { ",…" } else { "" };
        let number = numbers.join(",") + more;
        if !part.hide_numbers {
            self.put(&number, PIN_TEXT, DIM, &spots);
        }
        if !part.hide_names && n.name != "~" && n.name != n.number {
            let spots = [
                (inner - out, inside),
                second,
                near(second),
                first,
                near(first),
            ];
            self.put(&n.name, PIN_TEXT, DIM, &spots);
        }
    }
}
/// Places around a box, the near ones first.
fn around((a, b): Area) -> Vec<Spot> {
    let c = Pt::new((a.x.0 + b.x.0) / 2, (a.y.0 + b.y.0) / 2);
    let mut out = Vec::new();
    for d in (0..4).map(|k| Nm(GAP + k * GRID)) {
        let (l, r, t, u) = (a.x - d, b.x + d, a.y - d, b.y + d);
        let pt = |x, y| Pt { x, y };
        let mut sides = [
            (pt(r, c.y), (-1, 0)),
            (pt(l, c.y), (1, 0)),
            (pt(c.x, t), (0, 1)),
            (pt(c.x, u), (0, -1)),
        ];
        // The pins of a wide symbol are at its left and right ends.
        if b.x - a.x >= b.y - a.y {
            sides.rotate_left(2);
        }
        out.extend(sides);
        out.extend([
            (pt(r, a.y), (-1, 1)),
            (pt(l, a.y), (1, 1)),
            (pt(r, b.y), (-1, -1)),
            (pt(l, b.y), (1, -1)),
        ]);
    }
    out
}
/// Places for the name of a wire: above it or to its right, only then on the other side.
fn beside(path: &[Pt]) -> Vec<Spot> {
    let mut out = Vec::new();
    for other in [false, true] {
        for gap in [GAP, GAP * 2] {
            for s in path.windows(2) {
                let (a, b) = (s[0].min(s[1]), s[0].max(s[1]));
                let d = b - a;
                let part = |f: i64| a + Pt::new(d.x.0 * f / 4, d.y.0 * f / 4);
                if d.x.0.abs() < d.y.0.abs() {
                    let (gap, anchor) = if other { (-gap, 1) } else { (gap, -1) };
                    out.extend([2, 1, 3].map(|f| (part(f) + Pt::new(gap, 0), (anchor, 0))));
                    continue;
                }
                let (gap, anchor) = if other { (gap, -1) } else { (-gap, 1) };
                // A name longer than its wire starts or ends with it, clear of the pin at the other end.
                // The last two stand past its ends.
                let along = [
                    (2, 0),
                    (1, 0),
                    (3, 0),
                    (0, -1),
                    (4, 1),
                    (2, 1),
                    (2, -1),
                    (0, 1),
                    (4, -1),
                ];
                out.extend(along.map(|(f, x)| (part(f) + Pt::new(0, gap), (x, anchor))));
            }
        }
    }
    out
}
/// The boxes as they are drawn: the channels of a repeated one follow each other at the same place.
fn boxes(sheet: &Sheet) -> impl Iterator<Item = &[SheetRef]> {
    let one = |a: &SheetRef, b: &SheetRef| {
        let next = a.channel.zip(b.channel).is_some_and(|(a, b)| a.0 < b.0);
        next && (a.at, a.size, &a.ports) == (b.at, b.size, &b.ports)
    };
    sheet.children.chunk_by(one)
}
/// "CH1, CH3 to 4": a channel with a sheet of its own is not in the box any more.
fn channel_names(p: &Project, group: &[SheetRef]) -> String {
    let number = |c: &SheetRef| c.channel.map_or(0, |x| x.0);
    let runs = group.chunk_by(|a, b| number(a) + 1 == number(b));
    let name = |c: &SheetRef| p.sheets.get(&c.sheet).map_or("?", |s| s.name.as_str());
    let run = |r: &[SheetRef]| match r {
        [a, .., z] => format!("{} to {}", name(a), number(z)),
        [a] => name(a).to_owned(),
        [] => String::new(),
    };
    runs.map(run).collect::<Vec<_>>().join(", ")
}
fn labels(p: &Project, sheet: &Sheet) -> Vec<Text> {
    let mut l = Labeler::default();
    for w in sheet.wires.values() {
        w.path.windows(2).for_each(|s| l.line(s[0], s[1]));
    }
    let r = Pt::new(GRID / 3, GRID / 3);
    let (dots, _) = joints(p, sheet);
    let marks = dots.iter().chain(&sheet.no_connects);
    l.taken.extend(marks.map(|q| (*q - r, *q + r)));
    for d in sheet.shapes.values() {
        l.drawing(d, |q| q);
    }
    let known = |y: &Symbol| p.shown_part(y);
    // A two-pin part needs no pin texts; the supply unit of a larger one does.
    let labelled = |y: &Symbol| p.parts.get(&y.part).is_some_and(|q| q.pins.len() > 2);
    for y in sheet.symbols.values() {
        for d in known(y).iter().flat_map(|q| &q.drawings) {
            l.drawing(d, |q| place(q, y.at, y.rot, y.mirror));
        }
    }
    for y in sheet.symbols.values() {
        if let Some(part) = known(y).filter(|_| labelled(y)) {
            part.pins.iter().for_each(|n| l.pin(&part, y, n));
        }
    }
    for c in boxes(sheet).filter_map(<[_]>::first) {
        for (name, at) in &c.ports {
            let (a, b) = (*at - c.at, c.at + c.size - *at);
            let (dx, dy) = (Pt::new(GAP * 2, 0), Pt::new(0, GAP * 2));
            let spot = match a.x.min(b.x).min(a.y).min(b.y) {
                d if d == a.x => (*at + dx, (-1, 0)),
                d if d == b.x => (*at - dx, (1, 0)),
                d if d == a.y => (*at + dy, (0, -1)),
                _ => (*at - dy, (0, 1)),
            };
            l.put(name, PIN_TEXT, NET, &[spot]);
        }
    }
    l.taken
        .extend(sheet.children.iter().map(|c| (c.at, c.at + c.size)));
    for w in sheet.wires.values() {
        let Some(name) = &w.net_name else { continue };
        l.put(name, GRID, NET, &beside(&w.path));
    }
    // Only now: the box of a part with several units also holds the wires between them.
    l.taken
        .extend(sheet.symbols.values().map(|y| symbol_box(p, y)));
    for (group, c) in boxes(sheet).filter_map(|g| Some((g, g.first()?))) {
        let name = p.sheets.get(&c.sheet).map(|s| match c.channel {
            Some(_) => channel_names(p, group),
            None if c.repeat > 0 => format!("{} ({} channels)", s.name, c.repeat),
            None => s.name.clone(),
        });
        let spots = around((c.at, c.at + c.size));
        l.put(
            name.as_deref().unwrap_or("Missing sheet"),
            GRID,
            INK,
            &spots,
        );
    }
    for y in sheet.symbols.values() {
        let Some(part) = known(y) else { continue };
        let spots = around(symbol_box(p, y));
        if part.prefix == "#PWR" {
            l.put(&part.name, GRID, NET, &spots);
            continue;
        }
        // One block, so the value always stays next to its designator.
        let name = y.label();
        let name = Some(name.as_str()).filter(|d| !d.starts_with('#'));
        let value = y.fields.get("value").map(String::as_str);
        let absent = is_dnp(y).then_some("Not fitted");
        let lines = [name, value, absent].into_iter().flatten().map(str::trim);
        let lines: Vec<&str> = lines.filter(|t| !t.is_empty()).collect();
        l.put(&lines.join("\n"), GRID, INK, &spots);
    }
    l.out
}

/// Text runs along the sheet or upwards, never upside down, as on the canvas.
fn upright(rot: Angle) -> bool {
    rot.0.rem_euclid(180_000) == 90_000
}
fn drawing(pdf: &mut Pdf, v: View, d: &Drawing, color: Rgb, to: impl Fn(Pt) -> Pt) {
    let at = |q: &Pt| v.at(to(*q));
    let w = v.len(d.width).max(0.2);
    let paint = Paint {
        line: Some((w, color)),
        fill: Some(FILL),
    };
    match &d.kind {
        DrawingKind::Seg(Seg::Line { a, b }) => pdf.line(&[at(a), at(b)], w, color),
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => pdf.arc(at(a), at(mid), at(b), w, color),
        DrawingKind::Circle { c, r } => pdf.circle(at(c), v.len(*r), paint),
        DrawingKind::Poly(q) => {
            let rings: Vec<Vec<_>> = std::iter::once(&q.outer)
                .chain(&q.holes)
                .map(|r| r.iter().map(at).collect())
                .collect();
            pdf.rings(&rings, paint);
        }
        DrawingKind::Text {
            at: q,
            text,
            height,
            rot,
        } => {
            let rot = if upright(*rot) { 90.0 } else { 0.0 };
            let style = Style::new(v.len(*height), color).anchor(0, 0);
            pdf.text(at(q), text, Style { rot, ..style });
        }
    }
}
fn draw(pdf: &mut Pdf, p: &Project, sheet: &Sheet, labels: &[Text], v: View) {
    let wire = v.len(Nm(150_000)).max(0.25);
    for d in sheet.shapes.values() {
        drawing(pdf, v, d, DIM, |q| q);
    }
    for c in boxes(sheet).filter_map(<[_]>::first) {
        let paint = Paint {
            line: Some((wire, INK)),
            fill: Some(FILL),
        };
        pdf.rect(v.at(c.at), v.at(c.at + c.size), paint);
        for (_, q) in &c.ports {
            let r = Pt::new(GAP, GAP);
            let paint = Paint {
                line: None,
                fill: Some(NET),
            };
            pdf.rect(v.at(*q - r), v.at(*q + r), paint);
        }
    }
    for w in sheet.wires.values() {
        let path: Vec<_> = w.path.iter().map(|q| v.at(*q)).collect();
        pdf.line(&path, wire, WIRE);
    }
    let (dots, open) = joints(p, sheet);
    for q in dots {
        let paint = Paint {
            line: None,
            fill: Some(WIRE),
        };
        pdf.circle(v.at(q), v.len(Nm(400_000)), paint);
    }
    let mut cross = |lo: Pt, hi: Pt, color| {
        let (a, b) = (v.at(lo), v.at(hi));
        pdf.line(&[a, b], wire, color);
        pdf.line(&[(a.0, b.1), (b.0, a.1)], wire, color);
    };
    for q in &sheet.no_connects {
        cross(*q - Pt::new(GAP, GAP), *q + Pt::new(GAP, GAP), WARNING);
    }
    for y in sheet.symbols.values() {
        let Some(part) = p.shown_part(y) else {
            continue;
        };
        let (a, b) = symbol_box(p, y);
        let (a, b) = (v.at(a), v.at(b));
        pdf.target(crate::list::on_sheet(&y.designator), (a.0, a.1 - 30.0));
        pdf.link(a, b, crate::list::in_list(&y.designator));
        let to = |q: Pt| place(q, y.at, y.rot, y.mirror);
        for d in &part.drawings {
            drawing(pdf, v, d, INK, to);
        }
        if is_dnp(y) {
            // Over the body; the lines of the pins reach further out.
            let pin = |q: &Pt| part.pins.iter().any(|n| n.at == *q);
            let body = part.drawings.iter().filter(
                |d| !matches!(&d.kind, DrawingKind::Seg(Seg::Line { a, b }) if pin(a) || pin(b)),
            );
            let body: Vec<Pt> = body.flat_map(points).map(to).collect();
            let (a, b) = bounds(body.iter()).unwrap_or_else(|| symbol_box(p, y));
            let gap = Pt::new(GAP / 2, GAP / 2);
            let (a, b) = (v.at(a - gap), v.at(b + gap));
            pdf.line(&[a, b], wire * 1.5, NOT_FITTED);
            pdf.line(&[(a.0, b.1), (b.0, a.1)], wire * 1.5, NOT_FITTED);
        }
    }
    for q in open {
        let paint = Paint {
            line: Some((0.15, DIM)),
            fill: Some((255, 255, 255)),
        };
        pdf.circle(v.at(q), v.len(Nm(250_000)), paint);
    }
    for l in labels {
        let size = v.len(Nm(l.size));
        // Of the block, `area` gives the top; each line is anchored to the middle of its row.
        let top = v.at(l.area.0).1;
        let x = v.at(l.at).0;
        for (i, line) in l.text.lines().enumerate() {
            let y = top + size * (i as f64 + 0.5);
            let color = if line == "Not fitted" {
                NOT_FITTED
            } else {
                l.color
            };
            pdf.text((x, y), line, Style::new(size, color).anchor(l.anchor.0, 0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_touch_neither_symbols_nor_wires() {
        let p = samples::divider();
        let sheet = &p.sheets[&p.root];
        let all = labels(&p, sheet);
        for text in ["R1\n330", "D1\n1N4148", "GND", "in", "out"] {
            assert_eq!(all.iter().filter(|l| l.text == text).count(), 1, "{text}");
        }
        let mut busy: Vec<Area> = sheet.symbols.values().map(|s| symbol_box(&p, s)).collect();
        let runs = sheet.wires.values().flat_map(|w| w.path.windows(2));
        busy.extend(runs.filter_map(bounds_of));
        for (i, l) in all.iter().enumerate() {
            assert!(busy.iter().all(|b| !overlap(l.area, *b)), "{}", l.text);
            assert!(
                all[..i].iter().all(|m| !overlap(l.area, m.area)),
                "{}",
                l.text
            );
        }
    }
    #[test]
    fn a_net_name_stands_above_or_right_of_its_wire() {
        let place = |path: [Pt; 2]| {
            let mut l = Labeler::default();
            l.line(path[0], path[1]);
            l.put("SENSE", GRID, NET, &beside(&path));
            l.out[0].area
        };
        let g = |x, y| Pt::new(x * GRID, y * GRID);
        for path in [[g(0, 0), g(3, 0)], [g(3, 0), g(0, 0)]] {
            assert_eq!(place(path).1.y, Nm(-GAP));
        }
        assert_eq!(place([g(0, 3), g(0, 0)]).0.x, Nm(GAP));
        // The number of a pin at the right end pushes the name to the left, still above the wire.
        let mut l = Labeler::default();
        l.put("12", PIN_TEXT, DIM, &[(g(3, 0) - Pt::new(0, GAP), (1, 1))]);
        l.put("SENSE", GRID, NET, &beside(&[g(0, 0), g(3, 0)]));
        assert!(!overlap(l.out[0].area, l.out[1].area));
        assert_eq!(l.out[1].area.1.y, Nm(-GAP));
    }
    fn bounds_of(run: &[Pt]) -> Option<Area> {
        bounds(run.iter())
    }
    #[test]
    fn paper_with_a_frame_prints_as_placed() {
        let mut p = samples::divider();
        let scale = |p: &Project| pages(p)[0].label.scale.clone();
        assert_eq!(scale(&p), "2:1");
        p.sheets.get_mut(&p.root).unwrap().paper = "A4".into();
        assert_eq!(scale(&p), "1:1");
        // Something under the title block: the sheet is fitted instead.
        let mark = Pt::mm(250.0, 190.0);
        p.sheets.get_mut(&p.root).unwrap().no_connects.push(mark);
        assert_eq!(scale(&p), "1:2");
    }
    #[test]
    fn a_repeated_box_names_the_channels_it_has() {
        let mut p = samples::divider();
        let ids = [SheetId(7), SheetId(8)];
        for (id, name) in ids.into_iter().zip(["CH", "AMP2"]) {
            let new = Sheet {
                name: name.into(),
                ..Default::default()
            };
            p.sheets.insert(id, new);
            let at = Pt::mm(300.0, 50.0 * id.0 as f64);
            let new = SheetRef {
                sheet: id,
                at,
                size: Pt::mm(20.0, 20.0),
                ports: vec![],
                repeat: 4,
                channel: None,
            };
            p.sheets.get_mut(&p.root).unwrap().children.push(new);
        }
        for (apart, want) in [
            (vec![], "CH1 to 4"),
            (vec![2], "CH1, CH3 to 4"),
            // Without its first channel the box is still drawn.
            (vec![1], "CH2 to 4"),
            (vec![1, 3], "CH2, CH4"),
            (vec![1, 2, 4], "CH3"),
        ] {
            p.sheets.get_mut(&ids[0]).unwrap().apart = apart;
            let q = p.resolved();
            let sheet = &q.sheets[&q.root];
            assert_eq!(boxes(sheet).count(), 2, "{want}");
            let all = labels(&q, sheet);
            for text in [want, "AMP2_1 to 4"] {
                let n = all.iter().filter(|l| l.text == text).count();
                assert_eq!(n, 1, "{text}");
            }
        }
    }
    #[test]
    fn sheets_come_after_their_parent_and_only_once() {
        let mut p = Project {
            root: SheetId(5),
            ..Default::default()
        };
        for (id, children) in [
            (1, vec![]),
            (2, vec![3]),
            (3, vec![5]),
            (5, vec![3, 2]),
            (7, vec![7]),
        ] {
            let child = |c: &u128| SheetRef {
                repeat: 0,
                channel: None,
                sheet: SheetId(*c),
                at: Pt::default(),
                size: Pt::default(),
                ports: vec![],
            };
            let sheet = Sheet {
                name: id.to_string(),
                children: children.iter().map(child).collect(),
                ..Default::default()
            };
            p.sheets.insert(SheetId(id), sheet);
        }
        let names: Vec<&str> = order(&p).iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["5", "3", "2", "1", "7"]);
    }
}
