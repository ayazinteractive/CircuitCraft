//! Footprints (`.kicad_mod`).
use super::{angle, graphic, hidden, layer_ids, points, text};
use crate::sexp::{self, S};
use cc_fab::common::{self, bridged};
use cc_geom::{in_ring, ops, place};
use cc_model::*;
use std::collections::HashSet;

/// The number of pads with different numbers, without reading anything else.
pub fn pad_count(s: &str) -> u32 {
    let pads = s.split("(pad ").skip(1);
    let numbers: HashSet<&str> = pads
        .map(|p| match p.strip_prefix('"') {
            Some(p) => p.split('"').next().unwrap_or_default(),
            None => p.split_whitespace().next().unwrap_or_default(),
        })
        .filter(|n| !n.is_empty())
        .collect();
    numbers.len() as u32
}
pub fn parse_footprint(s: &str) -> Result<Footprint, String> {
    read(&sexp::parse(s)?, Angle(0), PadMargin::default())
}
/// The settings of a pad, footprint or board that say how large the openings are; what it leaves out stays `base`.
pub(crate) fn margin(s: &S, base: PadMargin) -> Result<PadMargin, String> {
    let get = |keys: [&str; 2]| {
        let v = keys.iter().find_map(|k| s.get(k));
        let v = v.map(|v| v.num(1)).transpose()?;
        // A hostile file must not make openings larger than any board.
        Ok::<_, String>(v.map(|v| v.clamp(-1000.0, 1000.0)))
    };
    let mask = get(["solder_mask_margin", "pad_to_mask_clearance"])?;
    let paste = get(["solder_paste_margin", "pad_to_paste_clearance"])?;
    let ratio = get(["solder_paste_margin_ratio", "pad_to_paste_clearance_ratio"])?;
    let older = get(["solder_paste_ratio", "solder_paste_ratio"])?;
    Ok(PadMargin {
        mask: mask.map_or(base.mask, Nm::mm),
        paste: paste.map_or(base.paste, Nm::mm),
        paste_ratio: ratio.or(older).unwrap_or(base.paste_ratio),
    })
}
/// `turn`: the angle of a footprint on a board. Angles of pads and texts include it in the file, positions do not.
/// `base`: the board's margins of mask and paste.
pub(crate) fn read(root: &S, turn: Angle, base: PadMargin) -> Result<Footprint, String> {
    if !matches!(root.head(), "footprint" | "module") {
        return Err("not a KiCad footprint".into());
    }
    let mut out = Footprint {
        name: root.arg(1).into(),
        ..Footprint::default()
    };
    let base = margin(root, base)?;
    for item in root.items() {
        match item.head() {
            "pad" => {
                let pads =
                    pads(item, turn, base).map_err(|e| format!("pad {}: {e}", item.arg(1)))?;
                out.pads.extend(pads);
                continue;
            }
            "model" => {
                out.models.extend(model(item)?);
                continue;
            }
            _ => {}
        }
        // Designator, value and their placeholders are drawn from the project, not from the library.
        let own = item.head() == "fp_text" && item.arg(1) == "user" && !item.arg(2).contains("${");
        out.drawings
            .extend(drawings(item, own.then(|| item.arg(2)), turn)?);
    }
    Ok(out)
}
/// A graphic item of a footprint or a board on each of its layers; `words` is the text of a text item.
pub(crate) fn drawings(item: &S, words: Option<&str>, turn: Angle) -> Result<Vec<Drawing>, String> {
    let named = item.get("layer").or(item.get("layers"));
    let named = named.map_or(&[][..], S::items).iter().skip(1);
    let layers: Vec<LayerId> = named.flat_map(|l| layer_ids(l.text())).collect();
    if layers.is_empty() {
        return Ok(vec![]);
    }
    let mut width = item.width()?;
    let mut kinds = graphic(item)?;
    if let Some(words) = words {
        let rot = Angle(angle(item.need("at")?)?.0 - turn.0);
        kinds.extend(text(item, words, rot, 1)?);
    }
    for k in &mut kinds {
        // A disc has no pen in the model; on the board edge a fill means nothing.
        if let DrawingKind::Circle { r, .. } = k
            && super::filled(item)
            && !layers.contains(&EDGE)
        {
            *r = *r + Nm(width.0.max(0) / 2);
            width = Nm(0);
        }
    }
    let on = |layer: &LayerId| {
        let layer = *layer;
        let one = move |kind| Drawing { layer, width, kind };
        kinds.iter().cloned().map(one).collect::<Vec<_>>()
    };
    Ok(layers.iter().flat_map(on).collect())
}
fn model(s: &S) -> Result<Option<Model3d>, String> {
    if hidden(s) || s.arg(1).is_empty() {
        return Ok(None);
    }
    let get = |key: &str, scale: f64, default: f64| -> Result<[f64; 3], String> {
        let Some(v) = s.get(key).and_then(|v| v.get("xyz")) else {
            return Ok([default; 3]);
        };
        Ok([v.num(1)? * scale, v.num(2)? * scale, v.num(3)? * scale])
    };
    Ok(Some(Model3d {
        path: s.arg(1).into(),
        // Old files give the position in inches.
        offset: match s.get("at") {
            Some(_) => get("at", 25.4, 0.0)?,
            None => get("offset", 1.0, 0.0)?,
        },
        scale: get("scale", 1.0, 1.0)?,
        rotate: get("rotate", 1.0, 0.0)?,
    }))
}
/// Usually one. A custom pad made of separate pieces becomes one pad per piece, all with the same number.
fn pads(s: &S, turn: Angle, base: PadMargin) -> Result<Vec<Pad>, String> {
    let at = s.need("at")?;
    let size = s.pt_of("size")?;
    let short = Nm(size.x.0.min(size.y.0));
    let ratio = |key: &str, default| s.get(key).map_or(Ok(default), |r| r.num(1));
    let (w, h) = (size.x.0 / 2, size.y.0 / 2);
    let mut shape = match s.arg(3) {
        "circle" => PadShape::Round,
        "oval" => PadShape::Oval,
        "roundrect" => PadShape::RoundRect {
            radius: Nm((short.0 as f64 * ratio("roundrect_rratio", 0.25)?).round() as i64),
        },
        "trapezoid" => match s.get("rect_delta") {
            Some(d) => {
                // The left and right sides differ by the first number, top and bottom by the second.
                let (dy, dx) = (Nm::mm(d.num(1)?).0 / 2, Nm::mm(d.num(2)?).0 / 2);
                PadShape::Polygon(vec![
                    Pt::new(-w - dx, h + dy),
                    Pt::new(-w + dx, -h - dy),
                    Pt::new(w - dx, -h + dy),
                    Pt::new(w + dx, h - dy),
                ])
            }
            None => PadShape::Rect,
        },
        _ => PadShape::Rect,
    };
    if let Some(corners) = s.get("chamfer") {
        let cut = (short.0 as f64 * ratio("chamfer_ratio", 0.2)?).round() as i64;
        let radius = match shape {
            PadShape::RoundRect { radius } => radius.0,
            _ => 0,
        };
        let has = |name: &str| corners.items().iter().any(|c| c.text() == name);
        shape = PadShape::Polygon(chamfered((w, h), radius, cut, &has));
    }
    let mut pad = Pad {
        margin: Default::default(),
        number: s.arg(1).into(),
        at: at.pt()?,
        rot: Angle(angle(at)?.0 - turn.0),
        size,
        shape,
        drill: None,
        layers: Vec::new(),
    };
    let layers = s.need("layers")?.items().iter().skip(1);
    for l in layers.flat_map(|l| layer_ids(l.text())) {
        if !pad.layers.contains(&l) {
            pad.layers.push(l);
        }
    }
    // A pad without copper is an opening of exactly its own size.
    if pad.layers.iter().any(|l| *l <= B_CU) {
        pad.margin = margin(s, base)?;
        if s.arg(3) == "custom"
            || matches!(pad.shape, PadShape::Polygon(_)) && s.get("chamfer").is_none()
        {
            // KiCad moves the edge of a free shape by the same length everywhere: the share of the width it states,
            // which for a custom pad is that of its anchor. It shrinks the mask by half of that size at most.
            let m = &mut pad.margin;
            let share = (size.x.0 as f64 * m.paste_ratio).round() as i64;
            m.paste = Nm(m.paste.0.saturating_add(share));
            m.mask = m.mask.max(Nm(-short.0 / 2));
            m.paste_ratio = 0.0;
        }
    }
    let drill = s.get("drill");
    let hole = match drill {
        Some(d) if d.arg(1) == "oval" => {
            let x = d.num(2)?;
            let y = if d.arg(3).is_empty() { x } else { d.num(3)? };
            Some(Pt::mm(x, y))
        }
        Some(d) if !d.arg(1).is_empty() => Some(Pt::mm(d.num(1)?, d.num(1)?)),
        _ => None,
    };
    pad.drill = hole.map(|size| Drill {
        size,
        plated: s.arg(2) != "np_thru_hole",
    });
    if let Some(o) = drill.and_then(|d| d.get("offset")) {
        let o = o.pt()?;
        if pad.drill.is_none() {
            pad.at = place(o, pad.at, pad.rot, false);
        } else if o != Pt::default() {
            // The model centres the hole, so the copper carries the offset.
            let ring = common::outline(&pad).into_iter().map(|p| p + o);
            pad.shape = PadShape::Polygon(ring.collect());
        }
    }
    if s.arg(3) == "custom" {
        return custom(s, pad);
    }
    Ok(vec![pad])
}
/// Corners in the order of `common::outline`, y down.
fn chamfered((w, h): (i64, i64), radius: i64, cut: i64, has: &dyn Fn(&str) -> bool) -> Vec<Pt> {
    let mut out = Vec::new();
    // Clockwise on screen: each corner is entered along the first axis and left along the second.
    for (name, x, y, along_y) in [
        ("top_left", -1, -1, true),
        ("top_right", 1, -1, false),
        ("bottom_right", 1, 1, true),
        ("bottom_left", -1, 1, false),
    ] {
        let corner = Pt::new(x * w, y * h);
        let side = |d: i64, vertical: bool| {
            corner
                + if vertical {
                    Pt::new(0, -y * d)
                } else {
                    Pt::new(-x * d, 0)
                }
        };
        if has(name) {
            out.extend([side(cut, along_y), side(cut, !along_y)]);
        } else if radius > 0 {
            let centre = corner - Pt::new(x * radius, y * radius);
            let from = side(radius, along_y) - centre;
            // Clockwise is negative in the model.
            out.extend((0..=8).map(|i| place(from, centre, Angle(-i * 11_250), false)));
        } else {
            out.push(corner);
        }
    }
    out
}
fn custom(s: &S, mut pad: Pad) -> Result<Vec<Pad>, String> {
    pad.shape = match s.get("options").and_then(|o| o.get("anchor")) {
        Some(a) if a.arg(1) == "rect" => PadShape::Rect,
        _ => PadShape::Round,
    };
    let solid = |outer| Poly {
        outer,
        holes: vec![],
    };
    let mut copper = vec![solid(common::outline(&pad))];
    let items = s.get("primitives").map_or(&[][..], S::items);
    for item in items {
        let pen = item.width()?;
        if item.head() == "gr_poly" {
            let ring = points(item)?;
            let edge: Vec<Pt> = ring.iter().chain(ring.first()).copied().collect();
            copper.push(solid(ring));
            copper.extend(stroke(&edge, pen));
            continue;
        }
        let fill = super::filled(item);
        for k in graphic(item)? {
            match k {
                DrawingKind::Seg(Seg::Line { a, b }) => copper.extend(stroke(&[a, b], pen)),
                DrawingKind::Seg(Seg::Arc { a, mid, b }) => {
                    copper.extend(stroke(&arc(a, mid, b), pen));
                }
                DrawingKind::Circle { c, r } => {
                    let half = Nm(pen.0.max(0) / 2);
                    let disc = |r: Nm| solid(circle(c, r));
                    let outer = [disc(r + half)];
                    if fill || half >= r {
                        copper.extend(outer);
                    } else {
                        copper.extend(ops::difference(&outer, &[disc(r - half)]));
                    }
                }
                DrawingKind::Poly(p) => copper.push(p),
                DrawingKind::Text { .. } => {}
            }
        }
    }
    let mut out = Vec::new();
    for piece in ops::union(&copper) {
        let ring = bridged(&piece)?;
        let mut pad = pad.clone();
        // Tracks end at the pad's position, so it has to lie on its copper.
        let first = out.is_empty() && pad.drill.is_some();
        if !first && !in_ring(Pt::default(), &ring) {
            let c = inner_point(&ring);
            pad.at = place(c, pad.at, pad.rot, false);
            pad.shape = PadShape::Polygon(ring.into_iter().map(|p| p - c).collect());
        } else {
            pad.shape = PadShape::Polygon(ring);
        }
        if !out.is_empty() {
            pad.drill = None;
        }
        if let PadShape::Polygon(r) = &pad.shape {
            let reach = |f: fn(&Pt) -> i64| Nm(2 * r.iter().map(f).max().unwrap_or(0));
            pad.size = Pt {
                x: reach(|p| p.x.0.abs()),
                y: reach(|p| p.y.0.abs()),
            };
        }
        out.push(pad);
    }
    Ok(out)
}
fn circle(c: Pt, r: Nm) -> Vec<Pt> {
    let at = |i| place(Pt { x: r, y: Nm(0) }, c, Angle(i * 11_250), false);
    (0..32).map(at).collect()
}
/// The area a round pen covers along a path.
fn stroke(path: &[Pt], pen: Nm) -> Vec<Poly> {
    let r = pen.0 / 2;
    if r <= 0 {
        return vec![];
    }
    let mut out = Vec::new();
    for w in path.windows(2) {
        let len = cc_geom::dist(w[0], w[1]);
        if len == 0.0 {
            continue;
        }
        let k = r as f64 / len;
        let d = w[1] - w[0];
        let n = Pt::new(
            (-d.y.0 as f64 * k).round() as i64,
            (d.x.0 as f64 * k).round() as i64,
        );
        let outer = vec![w[0] + n, w[1] + n, w[1] - n, w[0] - n];
        let holes = vec![];
        out.push(Poly { outer, holes });
    }
    out.extend(path.iter().map(|p| Poly {
        outer: circle(*p, Nm(r)),
        holes: vec![],
    }));
    out
}
pub(crate) fn arc(a: Pt, mid: Pt, b: Pt) -> Vec<Pt> {
    let Some(c) = common::centre(a, mid, b) else {
        return vec![a, b];
    };
    let angle = |p: Pt| ((c.y.0 - p.y.0) as f64).atan2((p.x.0 - c.x.0) as f64);
    let full = std::f64::consts::TAU;
    let mut sweep = (angle(b) - angle(a)).rem_euclid(full);
    if cc_geom::cross(a, mid, b) > 0 {
        sweep -= full;
    }
    let steps = 32;
    let turn = |i| Angle((sweep.to_degrees() * 1000.0 * f64::from(i) / f64::from(steps)) as i32);
    let mut out: Vec<Pt> = (0..steps)
        .map(|i| place(a - c, c, turn(i), false))
        .collect();
    out.push(b);
    out
}
/// A point inside the ring: the middle of the widest crossing half way between two corners.
pub(crate) fn inner_point(ring: &[Pt]) -> Pt {
    let mut ys: Vec<i64> = ring.iter().map(|p| p.y.0).collect();
    ys.sort_unstable();
    ys.dedup();
    let mut best = (0, ring.first().copied().unwrap_or_default());
    for y in ys.windows(2).map(|w| (w[0] + w[1]) / 2) {
        let mut xs = Vec::new();
        for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            if (a.y.0 > y) != (b.y.0 > y) {
                let run = i128::from(b.x.0 - a.x.0) * i128::from(y - a.y.0);
                xs.push(a.x.0 + (run / i128::from(b.y.0 - a.y.0)) as i64);
            }
        }
        xs.sort_unstable();
        for w in xs.as_chunks::<2>().0 {
            if w[1] - w[0] > best.0 {
                best = (w[1] - w[0], Pt::new((w[0] + w[1]) / 2, y));
            }
        }
    }
    best.1
}
