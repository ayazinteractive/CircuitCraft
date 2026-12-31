//! IPC-2581 revision C: one XML file with the board, its stack, its parts and its nets.
use crate::bom::html as escaped;
use crate::fabrication::{fabrication, mask_color};
use crate::features::{
    Feature, Hole, Owner, Primitive, Symbol, features, pad_net, segment, symbol,
};
use crate::handoff::{Frame, Job, Level, Names, bend, body, degrees, job_of, mm, now, up};
use crate::sheet::{info, title};
use crate::{Art, art, check_fills, opens, span};
use cc_model::*;
use std::collections::BTreeMap;
use std::fmt::Write;

/// Text for an attribute; XML has no way to write control characters.
fn x(s: &str) -> String {
    escaped(&s.replace(
        |c: char| c.is_control() || "\u{fffe}\u{ffff}".contains(c),
        " ",
    ))
}
/// `x="1" y="2"` for a point on the board.
fn at(p: Pt) -> String {
    let (x, y) = up(p);
    format!("x=\"{x}\" y=\"{y}\"")
}
#[derive(Default)]
struct Out {
    text: String,
    shapes: BTreeMap<Symbol, usize>,
    /// Pads and holes that look the same on every layer share a stack.
    stacks: BTreeMap<String, usize>,
    pens: BTreeMap<Nm, usize>,
}
fn steps(out: &mut String, ring: &[Pt]) {
    let Some(first) = ring.first() else { return };
    let _ = writeln!(out, "<PolyBegin {}/>", at(*first));
    for p in ring.iter().skip(1).chain([first]) {
        let _ = writeln!(out, "<PolyStepSegment {}/>", at(*p));
    }
}
fn curves(out: &mut String, ring: &[Seg]) {
    let ends = |s: &Seg| match s {
        Seg::Line { a, b } | Seg::Arc { a, b, .. } => (*a, *b),
    };
    if let Some(s) = ring.first() {
        let _ = writeln!(out, "<PolyBegin {}/>", at(ends(s).0));
    }
    for s in ring {
        let end = at(ends(s).1);
        let _ = match bend(s) {
            None => writeln!(out, "<PolyStepSegment {end}/>"),
            Some((c, clockwise)) => {
                let (cx, cy) = up(c);
                writeln!(
                    out,
                    "<PolyStepCurve {end} centerX=\"{cx}\" centerY=\"{cy}\" clockwise=\"{clockwise}\"/>"
                )
            }
        };
    }
}
fn xform(angle: Angle, mirror: bool) -> String {
    match (degrees(angle), mirror) {
        (a, false) if a == "0" => String::new(),
        (a, false) => format!("<Xform rotation=\"{a}\"/>\n"),
        (a, true) => format!("<Xform rotation=\"{a}\" mirror=\"true\"/>\n"),
    }
}
impl Out {
    fn line(&mut self, s: impl AsRef<str>) {
        self.text.push_str(s.as_ref());
        self.text.push('\n');
    }
    fn shape(&mut self, s: Symbol) -> String {
        let next = self.shapes.len() + 1;
        let n = self.shapes.entry(s).or_insert(next);
        format!("<StandardPrimitiveRef id=\"SHAPE_{n}\"/>")
    }
    fn pen(&mut self, width: Nm) -> String {
        let next = self.pens.len() + 1;
        let n = self.pens.entry(width).or_insert(next);
        format!("<LineDescRef id=\"PEN_{n}\"/>")
    }
    /// Lines, arcs and areas; not for shapes that sit on one point.
    fn drawn(&mut self, q: &Primitive) {
        match q {
            Primitive::Flash(..) => {}
            Primitive::Line(a, b, w) => {
                let ((ax, ay), (bx, by)) = (up(*a), up(*b));
                let pen = self.pen(*w);
                self.line(format!(
                    "<Line startX=\"{ax}\" startY=\"{ay}\" endX=\"{bx}\" endY=\"{by}\">{pen}</Line>"
                ));
            }
            Primitive::Arc {
                a,
                b,
                centre,
                clockwise,
                width,
            } => {
                let ((ax, ay), (bx, by), (cx, cy)) = (up(*a), up(*b), up(*centre));
                let pen = self.pen(*width);
                self.line(format!(
                    "<Arc startX=\"{ax}\" startY=\"{ay}\" endX=\"{bx}\" endY=\"{by}\" centerX=\"{cx}\" centerY=\"{cy}\" clockwise=\"{clockwise}\">{pen}</Arc>"
                ));
            }
            Primitive::Fill(q) => {
                self.line("<Contour>\n<Polygon>");
                steps(&mut self.text, &q.outer);
                self.line("</Polygon>");
                for h in q.holes.iter().filter(|h| h.len() > 2) {
                    self.line("<Cutout>");
                    steps(&mut self.text, h);
                    self.line("</Cutout>");
                }
                self.line("</Contour>");
            }
        }
    }
}
fn side(s: i8) -> &'static str {
    match s {
        -1 => "TOP",
        1 => "BOTTOM",
        _ => "INTERNAL",
    }
}
fn function(l: &Level) -> &'static str {
    match l.kind {
        LayerKind::Copper => "CONDUCTOR",
        LayerKind::Dielectric if l.prepreg() => "DIELPREG",
        LayerKind::Dielectric => "DIELCORE",
        LayerKind::Mask => "SOLDERMASK",
        LayerKind::Paste => "SOLDERPASTE",
        LayerKind::Silk => "SILKSCREEN",
        LayerKind::Fab => "ASSEMBLY",
        LayerKind::Courtyard => "COURTYARD",
        LayerKind::Edge => "BOARD_OUTLINE",
        LayerKind::User => "DOCUMENT",
    }
}
fn in_stack(l: &&Level) -> bool {
    matches!(
        l.kind,
        LayerKind::Copper | LayerKind::Dielectric | LayerKind::Mask
    )
}
fn copper_names<'a>(j: &'a Job) -> Vec<&'a str> {
    let copper = j.layers.iter().filter(|l| l.kind == LayerKind::Copper);
    copper.map(|l| l.name.as_str()).collect()
}

fn layers(o: &mut Out, j: &Job, copper: &[&str]) {
    for l in &j.layers {
        let place = match l.kind {
            LayerKind::Edge => "ALL",
            LayerKind::User => "NONE",
            _ => side(l.side),
        };
        o.line(format!(
            "<Layer name=\"{}\" layerFunction=\"{}\" side=\"{place}\" polarity=\"POSITIVE\"/>",
            l.name,
            function(l)
        ));
    }
    for (name, _, a, b) in &j.drills {
        o.line(format!(
            "<Layer name=\"{name}\" layerFunction=\"DRILL\" side=\"ALL\" polarity=\"POSITIVE\">\n<Span fromLayer=\"{}\" toLayer=\"{}\"/>\n</Layer>",
            copper[*a], copper[*b]
        ));
    }
    // The published lists of layer functions that we could read have none for a V-score; the name says it.
    if let Some(name) = &j.score {
        o.line(format!(
            "<Layer name=\"{name}\" layerFunction=\"DOCUMENT\" side=\"ALL\" polarity=\"POSITIVE\"/>"
        ));
    }
    let total = j.layers.iter().filter(in_stack);
    let total = mm(total.fold(Nm(0), |n, l| n + l.thickness));
    let zero = "tolPlus=\"0\" tolMinus=\"0\"";
    o.line(format!(
        "<Stackup name=\"Stackup\" overallThickness=\"{total}\" {zero} whereMeasured=\"MASK\" stackupStatus=\"PROPOSED\">\n<StackupGroup name=\"Stackup_Group\" thickness=\"{total}\" {zero}>"
    ));
    for (i, l) in (1..).zip(j.layers.iter().filter(in_stack)) {
        o.line(format!(
            "<StackupLayer layerOrGroupRef=\"{0}\" thickness=\"{1}\" {zero} sequence=\"{i}\">\n<SpecRef id=\"Spec_{0}\"/>\n</StackupLayer>",
            l.name,
            mm(l.thickness)
        ));
    }
    o.line("</StackupGroup>\n</Stackup>");
}
fn specs(o: &mut Out, p: &Project, j: &Job) {
    for l in j.layers.iter().filter(in_stack) {
        let material = match l.kind {
            LayerKind::Copper => "COPPER",
            LayerKind::Mask => "SOLDERMASK",
            _ => &l.name,
        };
        o.line(format!(
            "<Spec name=\"Spec_{}\">\n<General type=\"MATERIAL\">\n<Property text=\"{material}\"/>",
            l.name
        ));
        if l.kind == LayerKind::Mask {
            let c = mask_color(j.art.b);
            o.line(format!("<Property text=\"Color : {c}\"/>"));
        }
        o.line("</General>");
        if let Some(e) = l.epsilon.filter(|e| e.is_finite()) {
            o.line(format!(
                "<Dielectric type=\"DIELECTRIC_CONSTANT\">\n<Property value=\"{e}\"/>\n</Dielectric>"
            ));
        }
        o.line("</Spec>");
    }
    let words = fabrication(p);
    if !words.is_empty() {
        o.line("<Spec name=\"Fabrication\">\n<General type=\"MATERIAL\">");
        for (key, text) in words {
            o.line(format!("<Property text=\"{key} : {}\"/>", x(&text)));
        }
        o.line("</General>\n</Spec>");
    }
}
/// Name of the stack for a pad or via, which is defined on first use.
fn stack(
    o: &mut Out,
    hole: Option<(Nm, &str)>,
    pads: impl Iterator<Item = (String, Symbol, &'static str)>,
) -> String {
    let mut text = String::new();
    if let Some((d, plating)) = hole {
        let d = mm(d);
        let _ = writeln!(
            text,
            "<PadstackHoleDef name=\"Hole_{d}\" diameter=\"{d}\" platingStatus=\"{plating}\" plusTol=\"0\" minusTol=\"0\" x=\"0\" y=\"0\"/>"
        );
    }
    for (layer, shape, usage) in pads {
        let shape = o.shape(shape);
        let _ = writeln!(
            text,
            "<PadstackPadDef layerRef=\"{layer}\" padUse=\"{usage}\">\n<Location x=\"0\" y=\"0\"/>\n{shape}\n</PadstackPadDef>"
        );
    }
    let next = o.stacks.len() + 1;
    format!("PADSTACK_{}", o.stacks.entry(text).or_insert(next))
}
/// The stack of every pad and via.
fn stacks(o: &mut Out, j: &Job) -> Result<BTreeMap<Owner, String>, String> {
    let mut out = BTreeMap::new();
    let copper = copper_names(j);
    for (id, f) in &j.art.b.footprints {
        for (i, pad) in f.footprint.pads.iter().enumerate() {
            let on = j.layers.iter().filter_map(|l| Some((l.id?, &l.name)));
            let here = on
                .filter(|(l, _)| opens(pad, f, *l, &j.art.copper))
                .flat_map(|(l, name)| {
                    let shapes = crate::common::opening(pad, l).into_iter();
                    shapes.filter_map(|q| Some((name.clone(), symbol(&q, f.back)?, "REGULAR")))
                });
            let hole = pad.drill.as_ref().map(|d| {
                let plating = if d.plated { "PLATED" } else { "NONPLATED" };
                (d.size.x.min(d.size.y), plating)
            });
            out.insert(Owner::Pin(*id, i), stack(o, hole, here));
        }
    }
    for (id, v) in &j.art.b.vias {
        let (a, b) = span(v, &j.art.copper)?;
        let here = copper[a..=b].iter();
        let mask = j
            .layers
            .iter()
            .filter(|l| l.id.is_some_and(|l| crate::features::opened(j.art.b, v, l)));
        let here = here.map(|n| n.to_string());
        let here = here.chain(mask.map(|l| l.name.clone()));
        let here = here.map(|n| (n, Symbol::Round(v.size), "REGULAR"));
        out.insert(Owner::Via(*id), stack(o, Some((v.drill, "VIA")), here));
    }
    Ok(out)
}
fn packages(o: &mut Out, j: &Job) {
    for k in &j.packages {
        let f = k.footprint;
        let pin = |n: &&String| ["1", "a1"].contains(&n.to_lowercase().as_str());
        let first = k.pins.iter().find(pin).or(k.pins.first());
        let first = first.map_or(String::new(), |n| format!(" pinOne=\"{n}\""));
        let height = match f.height.0 {
            1.. => format!(" height=\"{}\"", mm(f.height)),
            _ => String::new(),
        };
        o.line(format!(
            "<Package name=\"{}\" type=\"OTHER\"{first} pinOneOrientation=\"OTHER\"{height}>\n<Outline>\n<Polygon>",
            k.name
        ));
        let (lo, hi) = body(f);
        let ring = [lo, Pt { x: hi.x, y: lo.y }, hi, Pt { x: lo.x, y: hi.y }];
        steps(&mut o.text, &ring);
        let pen = o.pen(crate::HAIRLINE);
        o.line(format!(
            "</Polygon>\n{pen}\n</Outline>\n<PickupPoint x=\"0\" y=\"0\"/>"
        ));
        for (tag, layer) in [("SilkScreen", F_SILK), ("AssemblyDrawing", LayerId(49))] {
            let drawn: Vec<Primitive> = f
                .drawings
                .iter()
                .filter(|d| d.layer == layer)
                .filter_map(|d| match &d.kind {
                    DrawingKind::Seg(s) => Some(segment(s, d.width)),
                    _ => None,
                })
                .collect();
            if drawn.is_empty() {
                continue;
            }
            o.line(format!(
                "<{tag}>\n<Marking markingUsage=\"NONE\">\n<UserSpecial>"
            ));
            drawn.iter().for_each(|q| o.drawn(q));
            o.line(format!("</UserSpecial>\n</Marking>\n</{tag}>"));
        }
        for (pad, name) in f.pads.iter().zip(&k.pins) {
            let Some(shape) = symbol(pad, false) else {
                continue;
            };
            let shape = o.shape(shape);
            let kind = if pad.drill.is_some() {
                "THRU"
            } else {
                "SURFACE"
            };
            let use_ = match &pad.drill {
                Some(d) if !d.plated => "MECHANICAL",
                _ => "ELECTRICAL",
            };
            o.line(format!(
                "<Pin number=\"{name}\" type=\"{kind}\" electricalType=\"{use_}\">\n{}<Location {}/>\n{shape}\n</Pin>",
                xform(pad.rot, false),
                at(pad.at)
            ));
        }
        o.line("</Package>");
    }
}
fn components(o: &mut Out, j: &Job, copper: &[&str]) {
    for c in &j.components {
        let (f, k) = (c.placed, &j.packages[c.package]);
        // This format turns first and mirrors afterwards.
        let turn = if f.back {
            -i64::from(f.rot.0)
        } else {
            f.rot.0.into()
        };
        o.line(format!(
            "<Component refDes=\"{}\" packageRef=\"{}\" part=\"{}\" layerRef=\"{}\" mountType=\"{}\">\n{}<Location {}/>\n</Component>",
            c.name,
            k.name,
            j.items[c.item].name,
            copper[if f.back { copper.len() - 1 } else { 0 }],
            if k.through { "THMT" } else { "SMT" },
            xform(Angle(turn.rem_euclid(360_000) as i32), f.back),
            at(f.at)
        ));
    }
}
/// The parts on each net, and where the net can be touched.
fn nets(o: &mut Out, j: &Job, copper: &[&str]) -> Result<(), String> {
    // The schema wants at least one pin in each of these; a net of vias and copper alone is only a physical one.
    let mut logical: BTreeMap<&str, String> = BTreeMap::new();
    let mut physical = logical.clone();
    for c in &j.components {
        let k = &j.packages[c.package];
        for (pad, pin) in c.placed.footprint.pads.iter().zip(&k.pins) {
            if let Some(net) = pad_net(c.placed, pad) {
                let _ = writeln!(
                    logical.entry(net).or_default(),
                    "<PinRef componentRef=\"{}\" pin=\"{pin}\"/>",
                    c.name
                );
            }
        }
    }
    let mut point = |o: &mut Out, net, p, layer, via, open, shape| {
        let exposure = if open { "EXPOSED" } else { "COVERED" };
        let node = if via { "MIDDLE" } else { "END" };
        let shape = o.shape(shape);
        let _ = writeln!(
            physical.entry(net).or_default(),
            "<PhyNetPoint {} layerRef=\"{layer}\" netNode=\"{node}\" exposure=\"{exposure}\" via=\"{via}\">\n{shape}\n</PhyNetPoint>",
            at(p)
        );
    };
    let sides = [(0, F_MASK), (copper.len() - 1, B_MASK)];
    for f in j.art.b.footprints.values() {
        for pad in &f.footprint.pads {
            let (Some(net), Some(shape)) = (pad_net(f, pad), symbol(pad, f.back)) else {
                continue;
            };
            for (i, mask) in &sides[..copper.len().min(2)] {
                if opens(pad, f, j.art.copper[*i], &j.art.copper) {
                    let open = opens(pad, f, *mask, &j.art.copper);
                    let p = crate::features::on_board(f, pad, Pt::default());
                    point(o, net, p, copper[*i], false, open, shape.clone());
                }
            }
        }
    }
    for v in j.art.b.vias.values() {
        let (a, b) = span(v, &j.art.copper)?;
        if let Some(net) = v
            .net
            .as_ref()
            .map(|n| n.0.as_str())
            .filter(|n| !n.is_empty())
        {
            let open = j.art.b.via(v).open;
            for (i, open) in [(a, open[0]), (b, open[1])] {
                point(o, net, v.at, copper[i], true, open, Symbol::Round(v.size));
            }
        }
    }
    for (net, pins) in logical {
        o.line(format!(
            "<LogicalNet name=\"{}\">\n{pins}</LogicalNet>",
            x(net)
        ));
    }
    if !physical.is_empty() {
        o.line("<PhyNetGroup name=\"Nets\" optimized=\"false\">");
        for (net, points) in physical {
            o.line(format!("<PhyNet name=\"{}\">\n{points}</PhyNet>", x(net)));
        }
        o.line("</PhyNetGroup>");
    }
    Ok(())
}
fn set(net: Option<&str>, dark: bool, more: &str) -> String {
    let net = net.map_or(String::new(), |n| format!(" net=\"{}\"", x(n)));
    let clear = if dark { "" } else { " polarity=\"NEGATIVE\"" };
    format!("<Set{net}{clear}{more}>")
}
fn layer_feature(
    o: &mut Out,
    j: &Job,
    name: &str,
    mut all: Vec<Feature>,
    stacks: &BTreeMap<Owner, String>,
    // The pads of a panel's own copper are its fiducials.
    fiducials: bool,
) {
    let refs: BTreeMap<FootprintId, _> = j.components.iter().map(|c| (c.id, c)).collect();
    // A set holds one net and one kind of thing; what clears comes last.
    let flash = |f: &Feature| {
        f.primitives()
            .iter()
            .any(|q| matches!(q, Primitive::Flash(..)))
    };
    let kind = |f: &Feature| match f.owner {
        Owner::Via(_) => 1,
        Owner::Pin(..) => 2,
        _ if flash(f) => 3,
        _ => 0,
    };
    let mut keyed: Vec<_> = all
        .drain(..)
        .map(|f| ((!f.dark, f.net, kind(&f)), f))
        .collect();
    keyed.sort_by_key(|k| k.0);
    o.line(format!("<LayerFeature layerRef=\"{name}\">"));
    for group in keyed.chunk_by(|a, b| a.0 == b.0) {
        let (clear, net, kind) = group[0].0;
        let more = match kind {
            1 => " padUsage=\"VIA\"",
            2 => " padUsage=\"TERMINATION\"",
            _ => "",
        };
        o.line(set(net, !clear, more));
        if kind == 0 {
            o.line("<Features>\n<Location x=\"0\" y=\"0\"/>\n<UserSpecial>");
        }
        for (_, f) in group {
            for q in f.primitives() {
                let Primitive::Flash(s, p, a) = q else {
                    o.drawn(&q);
                    continue;
                };
                let shape = o.shape(s);
                let place = format!("{}<Location {}/>\n{shape}", xform(a, false), at(p));
                let pin = match f.owner {
                    Owner::Pin(id, i) => refs.get(&id).and_then(|c| {
                        let pin = j.packages[c.package].pins.get(i)?;
                        Some(format!(
                            "\n<PinRef componentRef=\"{}\" pin=\"{pin}\"/>",
                            c.name
                        ))
                    }),
                    _ => None,
                };
                o.line(match stacks.get(&f.owner) {
                    Some(s) => format!(
                        "<Pad padstackDefRef=\"{s}\">\n{place}{}\n</Pad>",
                        pin.unwrap_or_default()
                    ),
                    None if fiducials => format!("<GlobalFiducial>\n{place}\n</GlobalFiducial>"),
                    None => format!("<Features>\n{place}\n</Features>"),
                });
            }
        }
        if kind == 0 {
            o.line("</UserSpecial>\n</Features>");
        }
        o.line("</Set>");
    }
    o.line("</LayerFeature>");
}
/// The edge of the board or panel on its layer.
fn edge_feature(o: &mut Out, name: &str, edge: &[Vec<Seg>]) {
    let all: Vec<Primitive> = edge.iter().flatten().map(|s| segment(s, Nm(0))).collect();
    lines_feature(o, name, &all);
}
fn lines_feature(o: &mut Out, name: &str, all: &[Primitive]) {
    o.line(format!(
        "<LayerFeature layerRef=\"{name}\">\n<Set>\n<Features>\n<Location x=\"0\" y=\"0\"/>\n<UserSpecial>"
    ));
    all.iter().for_each(|q| o.drawn(q));
    o.line("</UserSpecial>\n</Features>\n</Set>\n</LayerFeature>");
}
fn profile(o: &mut Out, edge: &[Vec<Seg>]) {
    o.line("<Datum x=\"0\" y=\"0\"/>\n<Profile>");
    for (i, ring) in edge.iter().enumerate() {
        let tag = if i == 0 { "Polygon" } else { "Cutout" };
        o.line(format!("<{tag}>"));
        curves(&mut o.text, ring);
        o.line(format!("</{tag}>"));
    }
    o.line("</Profile>");
}
/// The step that repeats the board and has the rails.
fn panel(o: &mut Out, j: &Job, f: &Frame, step: &str, name: &str) -> Result<(), String> {
    // shortcut: PALLET is not confirmed by a schema we could read, check when a CAM program refuses the file
    o.line(format!("<Step name=\"{name}\" type=\"PALLET\">"));
    profile(o, &f.edge);
    for (by, angle) in &f.copies {
        // One entry for each copy: programs do not agree whether nx counts the first one, and with dx = 0 it does
        // not matter.
        let (x, y) = up(*by);
        o.line(format!(
            "<StepRepeat stepRef=\"{step}\" x=\"{x}\" y=\"{y}\" nx=\"1\" ny=\"1\" dx=\"0\" dy=\"0\" angle=\"{}\" mirror=\"false\"/>",
            degrees(*angle)
        ));
    }
    let none = BTreeMap::new();
    for l in &j.layers {
        let Some(id) = l.id else { continue };
        let all = features(&f.art, &j.absent, id)?;
        if id == EDGE {
            edge_feature(o, &l.name, &f.edge);
        } else if !all.is_empty() {
            layer_feature(o, j, &l.name, all, &none, l.kind == LayerKind::Copper);
        }
    }
    let holes = crate::features::holes(f.art.b, &j.art.copper)?;
    drill_features(o, j, &holes, &none);
    if let Some(name) = &j.score {
        let line = |(a, b): &(Pt, Pt)| Primitive::Line(*a, *b, crate::HAIRLINE);
        let all: Vec<Primitive> = f.score.iter().map(line).collect();
        lines_feature(o, name, &all);
    }
    o.line("</Step>");
    Ok(())
}
fn drill_features(o: &mut Out, j: &Job, holes: &[Hole], stacks: &BTreeMap<Owner, String>) {
    let mut n = 0;
    for (name, plated, a, b) in &j.drills {
        let here = |h: &&Hole| (h.plated, h.from, h.to) == (*plated, *a, *b);
        if !holes.iter().any(|h| here(&h)) {
            continue;
        }
        o.line(format!("<LayerFeature layerRef=\"{name}\">"));
        for h in holes.iter().filter(here) {
            n += 1;
            let plating = match h.owner {
                Owner::Via(_) => "VIA",
                _ if h.plated => "PLATED",
                _ => "NONPLATED",
            };
            let more = stacks.get(&h.owner);
            let more = more.map_or(String::new(), |s| format!(" geometry=\"{s}\""));
            o.line(set(h.net, true, &more));
            let tolerance = "plusTol=\"0\" minusTol=\"0\"";
            if h.a == h.b {
                o.line(format!(
                    "<Hole name=\"H{n}\" diameter=\"{}\" platingStatus=\"{plating}\" {tolerance} {}/>",
                    mm(h.tool),
                    at(h.a)
                ));
            } else {
                let way = h.b - h.a;
                let angle = (-way.y.0 as f64).atan2(way.x.0 as f64).to_degrees() * 1000.0;
                let middle = h.a + Pt::new(way.x.0 / 2, way.y.0 / 2);
                let length = Nm(cc_geom::dist(h.a, h.b).round() as i64) + h.tool;
                o.line(format!(
                    "<SlotCavity name=\"H{n}\" platingStatus=\"{plating}\" {tolerance}>\n<Location {}/>\n{}<Oval width=\"{}\" height=\"{}\"/>\n</SlotCavity>",
                    at(middle),
                    xform(Angle(angle.round() as i32), false),
                    mm(length),
                    mm(h.tool)
                ));
            }
            o.line("</Set>");
        }
        o.line("</LayerFeature>");
    }
}
fn parts_list(o: &mut Out, j: &Job, step: &str, revision: &str, copper: &[&str]) {
    if j.items.is_empty() {
        return;
    }
    o.line(format!(
        "<Bom name=\"BOM\">\n<BomHeader assembly=\"{step}\" revision=\"{revision}\">\n<StepRef name=\"{step}\"/>\n</BomHeader>"
    ));
    for (i, item) in j.items.iter().enumerate() {
        let all = || j.components.iter().filter(move |c| c.item == i);
        let Some(first) = all().next() else { continue };
        let text = match item.cell("Description") {
            "" => String::new(),
            t => format!(" description=\"{}\"", x(t)),
        };
        // A part that is not fitted is listed but not counted.
        o.line(format!(
            "<BomItem OEMDesignNumberRef=\"{}\" quantity=\"{}\" pinCount=\"{}\" category=\"ELECTRICAL\"{text}>",
            item.name,
            all().filter(|c| c.fitted).count(),
            first.placed.footprint.pads.len()
        ));
        for c in all() {
            o.line(format!(
                "<RefDes name=\"{}\" packageRef=\"{}\" populate=\"{}\" layerRef=\"{}\"/>",
                c.name,
                j.packages[c.package].name,
                c.fitted,
                copper[if c.placed.back { copper.len() - 1 } else { 0 }]
            ));
        }
        o.line("<Characteristics category=\"ELECTRICAL\">");
        for (k, v) in item.cells.iter().filter(|c| c.0 != "Description") {
            o.line(format!(
                "<Textual definitionSource=\"CircuitCraft\" textualCharacteristicName=\"{}\" textualCharacteristicValue=\"{}\"/>",
                x(k),
                x(v)
            ));
        }
        o.line("</Characteristics>\n</BomItem>");
    }
    o.line("</Bom>");
}

/// The board in one file for fabrication, assembly and test.
pub fn ipc2581(p: &Project) -> Result<String, String> {
    write(p, art(p)?, None)
}
/// The same with a second step that repeats the board on a panel.
pub(crate) fn write(p: &Project, art: Art, frame: Option<&Frame>) -> Result<String, String> {
    let j = job_of(p, art, frame)?;
    check_fills(j.art.b)?;
    let copper = copper_names(&j);
    let mut taken = Names::default();
    let step = taken.entity(title(p), 64);
    let whole = frame.map(|_| taken.entity("Panel", 64));
    let revision = match info(p, "revision") {
        "" => "1".into(),
        r => x(r),
    };
    let mut o = Out::default();
    parts_list(&mut o, &j, &step, &revision, &copper);
    o.line(format!(
        "<Ecad name=\"{step}\">\n<CadHeader units=\"MILLIMETER\">"
    ));
    specs(&mut o, p, &j);
    o.line("</CadHeader>\n<CadData>");
    layers(&mut o, &j, &copper);
    o.line(format!("<Step name=\"{step}\" type=\"BOARD\">"));
    let before = std::mem::take(&mut o.text);
    let refs = stacks(&mut o, &j)?;
    let mut defined: Vec<(&String, &usize)> = o.stacks.iter().collect();
    defined.sort_by_key(|s| s.1);
    let defined: String = defined
        .into_iter()
        .map(|(t, n)| format!("<PadStackDef name=\"PADSTACK_{n}\">\n{t}</PadStackDef>\n"))
        .collect();
    o.text = before + &defined;
    profile(&mut o, &j.edge);
    packages(&mut o, &j);
    components(&mut o, &j, &copper);
    nets(&mut o, &j, &copper)?;
    for l in &j.layers {
        let Some(id) = l.id else { continue };
        let all = features(&j.art, &j.absent, id)?;
        if id == EDGE {
            // On a panel the tabs cross the edge of the board; only the panel says what is cut.
            if frame.is_none() {
                edge_feature(&mut o, &l.name, &j.edge);
            }
        } else if !all.is_empty() {
            layer_feature(&mut o, &j, &l.name, all, &refs, false);
        }
    }
    drill_features(&mut o, &j, &j.holes, &refs);
    o.line("</Step>");
    if let (Some(f), Some(name)) = (frame, &whole) {
        panel(&mut o, &j, f, &step, name)?;
    }
    o.line("</CadData>\n</Ecad>");

    let [year, month, day, h, m, s] = now();
    let date = format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}Z");
    // Companies have to be listed before parts can name them as the maker.
    let mut makers: BTreeMap<&str, usize> = BTreeMap::new();
    for i in &j.items {
        let next = makers.len() + 1;
        makers.entry(i.cell("Manufacturer")).or_insert(next);
    }
    makers.remove("");
    // Only what has a maker and a part number: the schema has no entry without one.
    let known: Vec<_> = j
        .items
        .iter()
        .filter_map(|i| {
            let (number, maker) = (i.cell("Part number"), i.cell("Manufacturer"));
            let n = makers.get(maker).filter(|_| !number.is_empty())?;
            Some((&i.name, x(number), n))
        })
        .collect();
    if !known.is_empty() {
        o.line(format!(
            "<Avl name=\"AVL\">\n<AvlHeader title=\"BOM\" source=\"CircuitCraft\" author=\"Owner\" datetime=\"{date}\" version=\"1\"/>"
        ));
        for (name, number, n) in &known {
            o.line(format!(
                "<AvlItem OEMDesignNumber=\"{name}\">\n<AvlVmpn qualified=\"false\" chosen=\"true\">\n<AvlMpn name=\"{number}\"/>\n<AvlVendor enterpriseRef=\"MAKER_{n}\"/>\n</AvlVmpn>\n</AvlItem>"
            ));
        }
        o.line("</Avl>");
    }
    o.line("</IPC-2581>");

    let mut head = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<IPC-2581 revision=\"C\" xmlns=\"http://webstds.ipc.org/2581\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:schemaLocation=\"http://webstds.ipc.org/2581 http://webstds.ipc.org/2581/IPC-2581C.xsd\">\n",
    );
    let _ = writeln!(
        head,
        "<Content roleRef=\"Owner\">\n<FunctionMode mode=\"USERDEF\"/>"
    );
    for name in whole.iter().chain([&step]) {
        let _ = writeln!(head, "<StepRef name=\"{name}\"/>");
    }
    let names = j.layers.iter().map(|l| &l.name);
    for name in names.chain(j.drills.iter().map(|d| &d.0)).chain(&j.score) {
        let _ = writeln!(head, "<LayerRef name=\"{name}\"/>");
    }
    if !j.items.is_empty() {
        head.push_str("<BomRef name=\"BOM\"/>\n");
    }
    if !known.is_empty() {
        head.push_str("<AvlRef name=\"AVL\"/>\n");
    }
    head.push_str("<DictionaryLineDesc units=\"MILLIMETER\">\n");
    for (w, n) in &o.pens {
        let _ = writeln!(
            head,
            "<EntryLineDesc id=\"PEN_{n}\">\n<LineDesc lineWidth=\"{}\" lineEnd=\"ROUND\"/>\n</EntryLineDesc>",
            mm(*w)
        );
    }
    head.push_str("</DictionaryLineDesc>\n<DictionaryStandard units=\"MILLIMETER\">\n");
    for (s, n) in &o.shapes {
        let _ = writeln!(head, "<EntryStandard id=\"SHAPE_{n}\">");
        let _ = match s {
            Symbol::Round(d) => writeln!(head, "<Circle diameter=\"{}\"/>", mm(*d)),
            Symbol::Rect(w, h) => writeln!(
                head,
                "<RectCenter width=\"{}\" height=\"{}\"/>",
                mm(*w),
                mm(*h)
            ),
            Symbol::Oval(w, h) => {
                writeln!(head, "<Oval width=\"{}\" height=\"{}\"/>", mm(*w), mm(*h))
            }
            Symbol::RoundRect(w, h, r) => writeln!(
                head,
                "<RectRound width=\"{}\" height=\"{}\" radius=\"{}\" upperRight=\"true\" upperLeft=\"true\" lowerRight=\"true\" lowerLeft=\"true\"/>",
                mm(*w),
                mm(*h),
                mm(*r)
            ),
            Symbol::Poly(ring) => {
                head.push_str("<Contour>\n<Polygon>\n");
                steps(&mut head, ring);
                writeln!(head, "</Polygon>\n</Contour>")
            }
        };
        head.push_str("</EntryStandard>\n");
    }
    head.push_str("</DictionaryStandard>\n</Content>\n<LogisticHeader>\n<Role id=\"Owner\" roleFunction=\"SENDER\"/>\n");
    let name = |key| match info(p, key) {
        "" => "UNKNOWN".to_owned(),
        v => x(v),
    };
    let _ = writeln!(
        head,
        "<Enterprise id=\"OWNER\" name=\"{}\" code=\"NONE\"/>",
        name("company")
    );
    for (maker, n) in &makers {
        let _ = writeln!(
            head,
            "<Enterprise id=\"MAKER_{n}\" name=\"{}\" code=\"NONE\"/>",
            x(maker)
        );
    }
    let _ = writeln!(
        head,
        "<Person name=\"{}\" enterpriseRef=\"OWNER\" roleRef=\"Owner\"/>\n</LogisticHeader>\n<HistoryRecord number=\"1\" origination=\"{date}\" software=\"CircuitCraft\" lastChange=\"{date}\">\n<FileRevision fileRevisionId=\"1\" comment=\"Exported by CircuitCraft\">\n<SoftwarePackage name=\"CircuitCraft\" revision=\"{}\" vendor=\"CircuitCraft\">\n<Certification certificationStatus=\"SELFTEST\"/>\n</SoftwarePackage>\n</FileRevision>\n</HistoryRecord>",
        name("author"),
        env!("CARGO_PKG_VERSION")
    );
    Ok(head + &o.text)
}
