//! KiCad formats; written only from published documentation.
/// Shared source, not a copy: neither crate depends on the other.
mod sexp;
use cc_fab::common;
use cc_model::*;
use sexp::S;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// KiCad 8 layer numbers; the cc-model constants use them too. 0..=31 are copper.
const TECH: [&str; 18] = [
    "B.Adhes",
    "F.Adhes",
    "B.Paste",
    "F.Paste",
    "B.SilkS",
    "F.SilkS",
    "B.Mask",
    "F.Mask",
    "Dwgs.User",
    "Cmts.User",
    "Eco1.User",
    "Eco2.User",
    "Edge.Cuts",
    "Margin",
    "B.CrtYd",
    "F.CrtYd",
    "B.Fab",
    "F.Fab",
];
fn layer_name(l: LayerId) -> Result<String, String> {
    match l.0 {
        0 => Ok("F.Cu".into()),
        n @ 1..=30 => Ok(format!("In{n}.Cu")),
        31 => Ok("B.Cu".into()),
        n => TECH
            .get(usize::from(n) - 32)
            .map(|s| s.to_string())
            .ok_or_else(|| format!("layer has no KiCad equivalent: {n}")),
    }
}
fn layer_ids(name: &str) -> Vec<LayerId> {
    if let Some(rest) = name.strip_prefix("*.").or(name.strip_prefix("F&B.")) {
        return ["F.", "B."]
            .iter()
            .flat_map(|side| layer_ids(&format!("{side}{rest}")))
            .collect();
    }
    (0..50)
        .map(LayerId)
        .filter(|l| layer_name(*l).is_ok_and(|n| n == name))
        .collect()
}
fn flip(l: LayerId) -> LayerId {
    match l.0 {
        0 => B_CU,
        31 => F_CU,
        n @ (32..=39 | 46..=49) => LayerId(n ^ 1),
        _ => l,
    }
}
fn angle(s: &S) -> Result<Angle, String> {
    if s.arg(3).is_empty() {
        return Ok(Angle(0));
    }
    Ok(Angle((s.num(3)? * 1000.0).round() as i32))
}
fn points(s: &S) -> Result<Vec<Pt>, String> {
    s.need("pts")?.all("xy").map(S::pt).collect()
}
fn lines(p: &[Pt]) -> Vec<DrawingKind> {
    p.windows(2)
        .map(|w| DrawingKind::Seg(Seg::Line { a: w[0], b: w[1] }))
        .collect()
}
fn ring(mut p: Vec<Pt>, filled: bool) -> Vec<DrawingKind> {
    if filled {
        return vec![DrawingKind::Poly(Poly {
            outer: p,
            holes: vec![],
        })];
    }
    p.extend(p.first().copied());
    lines(&p)
}
/// Shared body for symbol, footprint and pad drawings; an unknown item returns empty.
fn graphic(s: &S) -> Result<Vec<DrawingKind>, String> {
    let filled = s.get("fill").is_some_and(|f| {
        let v = f.get("type").unwrap_or(f).arg(1);
        matches!(v, "yes" | "solid" | "outline")
    });
    Ok(match s.head() {
        "polyline" if !filled => lines(&points(s)?),
        "polyline" | "fp_poly" => ring(points(s)?, filled),
        "fp_line" => lines(&[s.pt_of("start")?, s.pt_of("end")?]),
        "rectangle" | "fp_rect" => {
            let (a, b) = (s.pt_of("start")?, s.pt_of("end")?);
            ring(
                vec![a, Pt { x: b.x, y: a.y }, b, Pt { x: a.x, y: b.y }],
                filled,
            )
        }
        "arc" | "fp_arc" => vec![DrawingKind::Seg(Seg::Arc {
            a: s.pt_of("start")?,
            mid: s.pt_of("mid")?,
            b: s.pt_of("end")?,
        })],
        "circle" | "fp_circle" => {
            let c = s.pt_of("center")?;
            let r = match s.get("radius") {
                Some(r) => Nm::mm(r.num(1)?),
                None => Nm(cc_geom::dist(c, s.pt_of("end")?).round() as i64),
            };
            vec![DrawingKind::Circle { c, r }]
        }
        _ => vec![],
    })
}
fn map_pts(k: &mut DrawingKind, f: impl Fn(Pt) -> Pt) {
    match k {
        DrawingKind::Seg(Seg::Line { a, b }) => (*a, *b) = (f(*a), f(*b)),
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => (*a, *mid, *b) = (f(*a), f(*mid), f(*b)),
        DrawingKind::Circle { c, .. } => *c = f(*c),
        DrawingKind::Text { at, .. } => *at = f(*at),
        DrawingKind::Poly(p) => p
            .outer
            .iter_mut()
            .chain(p.holes.iter_mut().flatten())
            .for_each(|q| *q = f(*q)),
    }
}

pub fn parse_symbols(s: &str) -> Result<Vec<Part>, String> {
    let root = sexp::parse(s)?;
    if root.head() != "kicad_symbol_lib" {
        return Err("not a KiCad symbol library".into());
    }
    let by_name: BTreeMap<&str, &S> = root.all("symbol").map(|s| (s.arg(1), s)).collect();
    root.all("symbol")
        .map(|sym| {
            let mut chain = vec![sym];
            let mut base = sym;
            while let Some(e) = base.get("extends") {
                base = by_name
                    .get(e.arg(1))
                    .ok_or_else(|| format!("base symbol is missing: {}", e.arg(1)))?;
                if chain.len() > 16 {
                    return Err(format!("extends cycle: {}", sym.arg(1)));
                }
                chain.push(base);
            }
            let mut part = Part {
                name: sym.arg(1).into(),
                ..Part::default()
            };
            for p in chain.iter().rev().flat_map(|s| s.all("property")) {
                part.fields.insert(p.arg(1).into(), p.arg(2).into());
            }
            part.prefix = part.fields.remove("Reference").unwrap_or_default();
            symbol_body(base, &mut part).map_err(|e| format!("{}: {e}", part.name))?;
            Ok(part)
        })
        .collect()
}

fn symbol_body(sym: &S, part: &mut Part) -> Result<(), String> {
    let mut units: BTreeMap<u32, (Vec<Pin>, Vec<Drawing>)> = BTreeMap::new();
    for body in sym.all("symbol") {
        // Name: <symbol>_<unit>_<style>; style 2 is the De Morgan view.
        let mut tail = body.arg(1).rsplit('_');
        let style = tail.next().unwrap_or("");
        let unit = tail.next().and_then(|u| u.parse().ok()).unwrap_or(0);
        if !matches!(style, "0" | "1") {
            continue;
        }
        let (pins, drawings) = units.entry(unit).or_default();
        for item in body.items() {
            let width = item.width()?;
            let mut kinds = graphic(item)?;
            if item.head() == "pin" {
                let at = item.need("at")?;
                let mut pin = Pin {
                    number: item.need("number")?.arg(1).into(),
                    name: item.need("name")?.arg(1).into(),
                    at: at.pt()?,
                    dir: angle(at)?,
                    kind: match item.arg(1) {
                        "input" => PinKind::Input,
                        "output" | "tri_state" => PinKind::Output,
                        "bidirectional" => PinKind::Bidirectional,
                        "power_in" => PinKind::PowerIn,
                        "power_out" => PinKind::PowerOut,
                        "open_collector" => PinKind::OpenCollector,
                        "no_connect" => PinKind::NoConnect,
                        _ => PinKind::Passive,
                    },
                };
                let len = Nm::mm(item.get("length").map_or(Ok(0.0), |l| l.num(1))?);
                // In the file y points up: the y of the rotation is negated here, and everything is flipped together below.
                let d = cc_geom::place(Pt { x: len, y: Nm(0) }, Pt::new(0, 0), pin.dir, false);
                if len.0 > 0 {
                    kinds = lines(&[pin.at, pin.at + Pt::new(d.x.0, -d.y.0)]);
                }
                // In KiCad the angle points to the body, in the model away from it.
                pin.dir = Angle((pin.dir.0.rem_euclid(360_000) + 180_000) % 360_000);
                pins.push(pin);
            }
            drawings.extend(kinds.into_iter().map(|kind| Drawing {
                layer: LayerId::default(),
                width,
                kind,
            }));
        }
    }
    // The model has no units: multi-unit symbols are stacked vertically so that they do not overlap.
    let mut next_top: Option<i64> = None;
    for (unit, (mut pins, mut drawings)) in units {
        let mut ys = Vec::new();
        for d in &mut drawings {
            map_pts(&mut d.kind, |p| Pt::new(p.x.0, -p.y.0));
            let mut k = d.kind.clone();
            let seen = std::cell::RefCell::new(Vec::new());
            map_pts(&mut k, |p| {
                seen.borrow_mut().push(p.y.0);
                p
            });
            ys.extend(seen.into_inner());
        }
        for p in &mut pins {
            p.at = Pt::new(p.at.x.0, -p.at.y.0);
            ys.push(p.at.y.0);
        }
        if unit > 0 {
            let lo = ys.iter().min().copied().unwrap_or(0);
            let hi = ys.iter().max().copied().unwrap_or(0);
            const GRID: i64 = 1_270_000;
            let dy = next_top.map_or(0, |t| ((t - lo) / GRID + 1) * GRID);
            next_top = Some(hi + dy + 2 * GRID);
            let shift = |p: Pt| p + Pt::new(0, dy);
            drawings
                .iter_mut()
                .for_each(|d| map_pts(&mut d.kind, shift));
            pins.iter_mut().for_each(|p| p.at = shift(p.at));
        }
        part.pins.extend(pins);
        part.drawings.extend(drawings);
    }
    Ok(())
}

pub fn parse_footprint(s: &str) -> Result<Footprint, String> {
    let root = sexp::parse(s)?;
    if !matches!(root.head(), "footprint" | "module") {
        return Err("not a KiCad footprint".into());
    }
    let mut out = Footprint {
        name: root.arg(1).into(),
        ..Footprint::default()
    };
    for item in root.items() {
        if item.head() == "pad" {
            out.pads
                .push(pad(item).map_err(|e| format!("pad {}: {e}", item.arg(1)))?);
            continue;
        }
        let Some(layer) = item
            .get("layer")
            .and_then(|l| layer_ids(l.arg(1)).first().copied())
        else {
            continue;
        };
        let width = item.width()?;
        out.drawings.extend(
            graphic(item)?
                .into_iter()
                .map(|kind| Drawing { layer, width, kind }),
        );
    }
    Ok(out)
}
// shortcut: drill offset and trapezoid delta are ignored; only the first polygon of a custom pad is read.
fn pad(s: &S) -> Result<Pad, String> {
    let at = s.need("at")?;
    let size = s.pt_of("size")?;
    let shape = match s.arg(3) {
        "circle" => PadShape::Round,
        "oval" => PadShape::Oval,
        "roundrect" => PadShape::RoundRect {
            radius: Nm::mm(
                size.x.to_mm().min(size.y.to_mm())
                    * s.get("roundrect_rratio").map_or(Ok(0.25), |r| r.num(1))?,
            ),
        },
        "custom" => match s.get("primitives").and_then(|p| p.get("gr_poly")) {
            Some(p) => PadShape::Polygon(points(p)?),
            None => PadShape::Rect,
        },
        _ => PadShape::Rect,
    };
    let drill = match s.get("drill") {
        Some(d) if d.arg(1) == "oval" => {
            let x = d.num(2)?;
            let y = if d.arg(3).is_empty() { x } else { d.num(3)? };
            Some(Pt::mm(x, y))
        }
        Some(d) if !d.arg(1).is_empty() => Some(Pt::mm(d.num(1)?, d.num(1)?)),
        _ => None,
    };
    Ok(Pad {
        number: s.arg(1).into(),
        at: at.pt()?,
        rot: angle(at)?,
        size,
        shape,
        drill: drill.map(|size| Drill {
            size,
            plated: s.arg(2) != "np_thru_hole",
        }),
        layers: s
            .need("layers")?
            .items()
            .iter()
            .skip(1)
            .flat_map(|l| layer_ids(l.text()))
            .collect(),
    })
}

fn q(s: &str) -> String {
    let s = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{}\"", s.replace('\n', "\\n").replace('\r', "\\r"))
}
fn xy(p: Pt) -> String {
    format!("{} {}", p.x.to_mm(), p.y.to_mm())
}
fn pts(p: &[Pt]) -> String {
    let v: Vec<_> = p.iter().map(|p| format!("(xy {})", xy(*p))).collect();
    format!("(pts {})", v.join(" "))
}
fn deg(a: i32) -> f64 {
    f64::from(a.rem_euclid(360_000)) / 1000.0
}
fn drawing(d: &Drawing, pre: &str, layer: LayerId, turn: i32) -> Result<String, String> {
    let tail = format!(
        "(stroke (width {}) (type solid)) (layer {})",
        d.width.to_mm(),
        q(&layer_name(layer)?)
    );
    Ok(match &d.kind {
        DrawingKind::Seg(Seg::Line { a, b }) => {
            format!("({pre}_line (start {}) (end {}) {tail})\n", xy(*a), xy(*b))
        }
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => format!(
            "({pre}_arc (start {}) (mid {}) (end {}) {tail})\n",
            xy(*a),
            xy(*mid),
            xy(*b)
        ),
        DrawingKind::Circle { c, r } => {
            // Without a pen width a circle is a disc, as in the Gerber output.
            let disc = d.width.0 <= 0 && layer != EDGE;
            format!(
                "({pre}_circle (center {}) (end {}) {tail} (fill {}))\n",
                xy(*c),
                xy(*c + Pt { x: *r, y: Nm(0) }),
                if disc { "solid" } else { "none" }
            )
        }
        DrawingKind::Poly(p) => {
            // The board edge is not a fill; holes are separate closed rings.
            let fill = if layer == EDGE { "none" } else { "solid" };
            if layer != EDGE && !p.holes.is_empty() {
                return Err("cannot write a filled polygon with holes to KiCad".into());
            }
            std::iter::once(&p.outer)
                .chain(&p.holes)
                .map(|r| format!("({pre}_poly {} {tail} (fill {fill}))\n", pts(r)))
                .collect()
        }
        DrawingKind::Text {
            at,
            text,
            height,
            rot,
        } => {
            let h = height.to_mm();
            let user = if pre == "fp" { "user " } else { "" };
            let back = layer_name(layer)?.starts_with("B.");
            format!(
                "({pre}_text {user}{} (at {} {}) (layer {}) (effects (font (size {h} {h}) (thickness {})){}))\n",
                q(text),
                xy(*at),
                deg(rot.0 + turn),
                q(&layer_name(layer)?),
                h * 0.15,
                if back { " (justify mirror)" } else { "" }
            )
        }
    })
}

/// Fills have no holes in this format: each hole is joined to the outer ring by a zero-width bridge that runs right from its rightmost corner.
fn bridged(p: &Poly) -> Result<Vec<Pt>, String> {
    let mut out = p.outer.clone();
    let mut holes: Vec<_> = p
        .holes
        .iter()
        .filter_map(|h| Some((h.iter().enumerate().max_by_key(|(_, q)| q.x)?, h)))
        .collect();
    // Rightmost first: any hole that could block the bridge is already part of the ring.
    holes.sort_by_key(|((_, q), _)| std::cmp::Reverse(q.x));
    for ((start, m), hole) in holes {
        let (i, x) = (0..out.len())
            .filter_map(|i| {
                let (a, b) = (out[i], out[(i + 1) % out.len()]);
                if (a.y > m.y) == (b.y > m.y) {
                    return None;
                }
                let run = i128::from(b.x.0 - a.x.0) * i128::from(m.y.0 - a.y.0);
                let x = a.x.0 + (run / i128::from(b.y.0 - a.y.0)) as i64;
                (x >= m.x.0).then_some((i, x))
            })
            .min_by_key(|(_, x)| *x)
            .ok_or("zone fill has a hole outside its outer ring")?;
        let foot = Pt { x: Nm(x), y: m.y };
        let (tail, head) = hole.split_at(start);
        let bridge: Vec<Pt> = [foot]
            .iter()
            .chain(head)
            .chain(tail)
            .chain([m, &foot])
            .copied()
            .collect();
        out.splice(i + 1..i + 1, bridge);
    }
    Ok(out)
}

/// KiCad 8 format (20240108). Up-to-date zone fills are written too.
pub fn write_pcb(p: &Project) -> Result<String, String> {
    let b = p.board.as_ref().ok_or("project has no board")?;
    let names: BTreeSet<&str> = b
        .footprints
        .values()
        .flat_map(|f| f.nets.values())
        .chain(b.tracks.values().filter_map(|t| t.net.as_ref()))
        .chain(b.vias.values().filter_map(|v| v.net.as_ref()))
        .chain(b.zones.values().filter_map(|z| z.net.as_ref()))
        .map(|n| n.0.as_str())
        .filter(|n| !n.is_empty())
        .collect();
    let nets: BTreeMap<&str, usize> = names.into_iter().zip(1..).collect();
    let net = |n: &Option<NetName>| {
        n.as_ref()
            .and_then(|n| nets.get(n.0.as_str()))
            .copied()
            .unwrap_or(0)
    };
    let mut o = String::from(
        "(kicad_pcb (version 20240108) (generator \"circuitcraft\") (generator_version \"8.0\")\n(general (thickness 1.6))\n(paper \"A4\")\n(layers\n",
    );
    let mut copper = BTreeSet::from([F_CU, B_CU]);
    copper.extend(
        b.layers
            .iter()
            .filter(|l| l.kind == LayerKind::Copper)
            .map(|l| l.id),
    );
    for l in copper.into_iter().chain((32..50).map(LayerId)) {
        let kind = if l.0 < 32 { "signal" } else { "user" };
        let _ = writeln!(o, "({} {} {kind})", l.0, q(&layer_name(l)?));
    }
    o.push_str(")\n(setup (pad_to_mask_clearance 0))\n(net 0 \"\")\n");
    for (n, i) in &nets {
        let _ = writeln!(o, "(net {i} {})", q(n));
    }
    for (id, at) in common::designators(b) {
        if let Some(f) = b.footprints.get(&id) {
            footprint(&mut o, f, at, &nets)?;
        }
    }
    for d in &b.outline {
        o += &drawing(d, "gr", EDGE, 0)?;
    }
    for d in b.drawings.values() {
        o += &drawing(d, "gr", d.layer, 0)?;
    }
    let lock = |l: bool| if l { " (locked yes)" } else { "" };
    for t in b.tracks.values() {
        let shape = match &t.seg {
            Seg::Line { a, b } => format!("segment (start {}) (end {})", xy(*a), xy(*b)),
            Seg::Arc { a, mid, b } => {
                format!("arc (start {}) (mid {}) (end {})", xy(*a), xy(*mid), xy(*b))
            }
        };
        let _ = writeln!(
            o,
            "({shape} (width {}){} (layer {}) (net {}))",
            t.width.to_mm(),
            lock(t.locked),
            q(&layer_name(t.layer)?),
            net(&t.net)
        );
    }
    for v in b.vias.values() {
        let through = v.from.min(v.to) == F_CU && v.from.max(v.to) == B_CU;
        let _ = writeln!(
            o,
            "(via{} (at {}) (size {}) (drill {}) (layers {} {}){} (net {}))",
            if through { "" } else { " blind" },
            xy(v.at),
            v.size.to_mm(),
            v.drill.to_mm(),
            q(&layer_name(v.from)?),
            q(&layer_name(v.to)?),
            lock(v.locked),
            net(&v.net)
        );
    }
    for z in b.zones.values() {
        let layers: Result<Vec<_>, _> = z.layers.iter().map(|l| layer_name(*l)).collect();
        let layers: Vec<_> = layers?.iter().map(|l| q(l)).collect();
        let body = if z.keepout {
            "(keepout (tracks not_allowed) (vias not_allowed) (pads not_allowed) (copperpour not_allowed) (footprints allowed)) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5))"
        } else {
            // The thermal gap of cc-pour; with another value KiCad reports missing spokes.
            "(fill yes (thermal_gap 0.25) (thermal_bridge_width 0.5))"
        };
        let mut fill = String::new();
        if z.filled_at.is_some() && !z.keepout {
            for (l, polys) in z.fill.iter().filter(|(l, _)| z.layers.contains(l)) {
                for p in polys.iter().filter(|p| p.outer.len() > 2) {
                    let _ = write!(
                        fill,
                        "\n(filled_polygon (layer {}) {})",
                        q(&layer_name(*l)?),
                        pts(&bridged(p)?)
                    );
                }
            }
        }
        let _ = writeln!(
            o,
            "(zone (net {}) (net_name {}) (layers {}) (hatch edge 0.5) (priority {}) (connect_pads (clearance 0.2)) (min_thickness 0.25) (filled_areas_thickness no) {body} (polygon {}){fill})",
            net(&z.net),
            q(z.net.as_ref().map_or("", |n| &n.0)),
            layers.join(" "),
            z.priority,
            pts(&z.outline)
        );
    }
    o.push_str(")\n");
    Ok(o)
}

fn footprint(
    o: &mut String,
    f: &Placed,
    label: Pt,
    nets: &BTreeMap<&str, usize>,
) -> Result<(), String> {
    // In the file, items on the back are already mirrored; the pad angle is absolute.
    let side = |l: LayerId| if f.back { flip(l) } else { l };
    let local = |p: Pt| if f.back { Pt::new(-p.x.0, p.y.0) } else { p };
    let turn = |a: i32| if f.back { -a } else { a };
    let mirror = if f.back { " (justify mirror)" } else { "" };
    let _ = writeln!(
        o,
        "(footprint {}{} (layer {}) (at {} {})",
        q(&f.footprint.name),
        if f.locked { " (locked yes)" } else { "" },
        q(&layer_name(side(F_CU))?),
        xy(f.at),
        deg(f.rot.0)
    );
    let top = f.footprint.pads.iter().map(|p| p.at.y.0 - p.size.y.0 / 2);
    let above = Pt::new(0, top.min().unwrap_or(0) - 1_000_000);
    // Positions are relative to the turned part, text angles are absolute.
    let label = cc_geom::place(label - f.at, Pt::default(), Angle(-f.rot.0), false);
    let size = common::HEIGHT.to_mm();
    for (key, val, layer, at, turn) in [
        ("Reference", &f.designator, F_SILK, label, 0),
        ("Value", &f.footprint.name, LayerId(49), above, f.rot.0),
    ] {
        let _ = writeln!(
            o,
            "(property {} {} (at {} {}) (layer {}) (effects (font (size {size} {size}) (thickness {})){mirror}))",
            q(key),
            q(val),
            xy(at),
            deg(turn),
            q(&layer_name(side(layer))?),
            size * 0.15
        );
    }
    let tht = f.footprint.pads.iter().any(|p| p.drill.is_some());
    let _ = writeln!(o, "(attr {})", if tht { "through_hole" } else { "smd" });
    for d in &f.footprint.drawings {
        let mut d = d.clone();
        map_pts(&mut d.kind, local);
        if let DrawingKind::Text { rot, .. } = &mut d.kind {
            rot.0 = turn(rot.0);
        }
        *o += &drawing(&d, "fp", side(d.layer), f.rot.0)?;
    }
    for p in &f.footprint.pads {
        let kind = match &p.drill {
            None => "smd",
            Some(d) if d.plated => "thru_hole",
            Some(_) => "np_thru_hole",
        };
        let mut size = p.size;
        let (shape, extra) = match &p.shape {
            PadShape::Round => ("circle", String::new()),
            PadShape::Rect => ("rect", String::new()),
            PadShape::Oval => ("oval", String::new()),
            PadShape::RoundRect { radius } => {
                let short = p.size.x.0.min(p.size.y.0).max(1);
                let ratio = (radius.0 as f64 / short as f64).clamp(0.0, 0.5);
                ("roundrect", format!(" (roundrect_rratio {ratio})"))
            }
            PadShape::Polygon(v) => {
                size = Pt::mm(0.1, 0.1);
                let v: Vec<_> = v.iter().map(|q| local(*q)).collect();
                (
                    "custom",
                    format!(
                        " (options (clearance outline) (anchor circle)) (primitives (gr_poly {} (width 0) (fill yes)))",
                        pts(&v)
                    ),
                )
            }
        };
        let drill = p.drill.as_ref().map_or(String::new(), |d| {
            if d.size.x == d.size.y {
                format!(" (drill {})", d.size.x.to_mm())
            } else {
                format!(" (drill oval {})", xy(d.size))
            }
        });
        let mut layers = Vec::new();
        for l in common::pad_layers(p) {
            layers.push(match l.0 {
                // A pad with a hole also passes through the inner layers.
                0..=31 if p.drill.is_some() => q("*.Cu"),
                _ => q(&layer_name(side(l))?),
            });
        }
        layers.sort();
        layers.dedup();
        let net = f
            .nets
            .get(&p.number)
            .and_then(|n| {
                nets.get(n.0.as_str())
                    .map(|i| format!(" (net {i} {})", q(&n.0)))
            })
            .unwrap_or_default();
        let _ = writeln!(
            o,
            "(pad {} {kind} {shape} (at {} {}) (size {}){drill} (layers {}){extra}{net})",
            q(&p.number),
            xy(local(p.at)),
            deg(f.rot.0 + turn(p.rot.0)),
            xy(size),
            layers.join(" ")
        );
    }
    o.push_str(")\n");
    Ok(())
}

#[cfg(test)]
mod tests;
