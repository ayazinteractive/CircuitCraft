//! Board commands: shapes, holes, zones, keepouts, stackup, stitching and teardrops.
use crate::run::{MAX_POINT, Res, bad, board, board_mut, copper, err, missing, params, parse};
use crate::{Access, CommandError, CommandSpec, Effect};
use cc_drc::{Drc, TEARDROP, impedance};
use cc_geom::{cross, dist_pt_seg, in_ring, segments_touch, strictly_inside};
use cc_model::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

macro_rules! schema {
    (pt) => { r#"{"type":"object","properties":{"x":{"type":"integer"},"y":{"type":"integer"}},"required":["x","y"],"additionalProperties":false}"# };
    (seg) => { concat!(r#"{"oneOf":[{"type":"object","properties":{"Line":{"type":"object","properties":{"a":"#, schema!(pt), r#","b":"#, schema!(pt), r#"},"required":["a","b"]}},"required":["Line"],"additionalProperties":false},{"type":"object","properties":{"Arc":{"type":"object","properties":{"a":"#, schema!(pt), r#","mid":"#, schema!(pt), r#","b":"#, schema!(pt), r#"},"required":["a","mid","b"]}},"required":["Arc"],"additionalProperties":false}]}"#) };
    (ring) => { concat!(r#"{"type":"array","minItems":3,"items":"#, schema!(pt), "}") };
    (path) => { concat!(r#"{"type":"array","minItems":2,"items":"#, schema!(seg), "}") };
    (kind) => { concat!(r#"{"oneOf":[{"type":"object","properties":{"Seg":"#, schema!(seg), r#"},"required":["Seg"],"additionalProperties":false},{"type":"object","properties":{"Circle":{"type":"object","properties":{"c":"#, schema!(pt), r#","r":{"type":"integer","minimum":1}},"required":["c","r"]}},"required":["Circle"],"additionalProperties":false},{"type":"object","properties":{"Poly":{"type":"object","properties":{"outer":"#, schema!(ring), r#","holes":{"type":"array","items":"#, schema!(ring), r#"}},"required":["outer","holes"]}},"required":["Poly"],"additionalProperties":false},{"type":"object","properties":{"Text":{"type":"object","properties":{"at":"#, schema!(pt), r#","text":{"type":"string","minLength":1},"height":{"type":"integer","minimum":1},"rot":{"type":"integer","description":"Thousandths of a degree"}},"required":["at","text","height","rot"]}},"required":["Text"],"additionalProperties":false}]}"#) };
    (layer) => { r#"{"type":"integer","minimum":0,"maximum":65535}"# };
}
pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "board.shape",
        label: "Draw on board",
        icon: "rectangle",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"Adds a drawing, or replaces the one with this id. Lengths in nm. Circles and polygons with width 0 are filled. Text and shapes on copper are real copper without a net","properties":{"id":{"type":"string"},"layer":"#,
            schema!(layer),
            r#","kind":"#,
            schema!(kind),
            r#","width":{"type":"integer","minimum":0}},"required":["layer","kind"],"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "board.hole",
        label: "Place mounting hole",
        icon: "pad",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"Diameters in nm. A size above the drill makes a plated hole with a copper ring","properties":{"at":"#,
            schema!(pt),
            r#","drill":{"type":"integer","minimum":1},"size":{"type":"integer","minimum":1}},"required":["at","drill"],"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "board.outline_path",
        label: "Set board shape",
        icon: "rectangle",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"Closed board edge: every segment starts where the one before ends. cutouts replaces every cut-out; leave it out to keep them","properties":{"path":"#,
            schema!(path),
            r#","cutouts":{"type":"array","items":"#,
            schema!(path),
            r#"}},"required":["path"],"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "board.stackup",
        label: "Set layer stack",
        icon: "layer",
        shortcut: None,
        effect: Effect::Edit,
        input: r#"{"type":"object","description":"All layers from top to bottom. Copper: id 0 on top, 31 at the bottom, inner layers 1 to 30 in rising order, 2 to 8 in all, with a dielectric (id 50 or above, with epsilon_r) between neighbours. Mask, silkscreen and other layers left out are kept as they are","properties":{"layers":{"type":"array","minItems":3,"items":{"type":"object","properties":{"id":{"type":"integer","minimum":0,"maximum":65535},"name":{"type":"string","minLength":1},"kind":{"enum":["Copper","Dielectric","Mask","Paste","Silk","Fab","Courtyard","Edge","User"]},"thickness":{"type":"integer","minimum":0},"epsilon_r":{"type":["number","null"]}},"required":["id","name","kind","thickness"],"additionalProperties":false}}},"required":["layers"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "board.impedance",
        label: "Calculate impedance",
        icon: "tune",
        shortcut: None,
        effect: Effect::Read,
        input: r#"{"type":"object","description":"Track impedance from the layer stack; the neighbouring copper layers count as solid planes. With gap: a differential pair, and ohms is the differential impedance","properties":{"layer":{"type":"integer","minimum":0,"maximum":65535},"width":{"type":"integer","minimum":1},"gap":{"type":"integer","minimum":1},"target":{"type":"number","exclusiveMinimum":0,"description":"Ohms; the reply holds the width for it"}},"required":["layer","width"],"additionalProperties":false}"#,
    },
    CommandSpec {
        id: "zone.set",
        label: "Set zone",
        icon: "pour",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"Adds a copper zone or keepout, or changes the one with this id; then net, priority and keepout keep their value if left out. Run pour.fill afterwards","properties":{"id":{"type":"string"},"net":{"type":"string"},"layers":{"type":"array","minItems":1,"items":"#,
            schema!(layer),
            r#"},"outline":"#,
            schema!(ring),
            r#","priority":{"type":"integer","minimum":0,"maximum":999999},"keepout":{"type":"boolean"}},"required":["layers","outline"],"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "pour.stitch",
        label: "Stitch zones",
        icon: "via",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"Vias on a fixed grid wherever the zones of the net overlap on all their layers and the design rules leave room. Run pour.fill afterwards","properties":{"net":{"type":"string"},"pitch":{"type":"integer","minimum":1},"area":"#,
            schema!(ring),
            r#","finish":"#,
            crate::finish::finish_schema!(),
            r#"},"required":["net","pitch"],"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "route.teardrops",
        label: "Teardrops",
        icon: "via",
        shortcut: None,
        effect: Effect::Edit,
        input: r#"{"type":"object","description":"Widens tracks where they meet pads and vias, or removes that copper again. Run pour.fill afterwards, and again after tracks move","properties":{"enable":{"type":"boolean"},"nets":{"type":"array","items":{"type":"string"}}},"required":["enable"],"additionalProperties":false}"#,
    },
];
params! {
    ShapeP { id: Option<ShapeId>, layer: LayerId, kind: DrawingKind, width: Option<Nm> }
    HoleP { at: Pt, drill: Nm, size: Option<Nm> }
    OutlineP { path: Vec<Seg>, cutouts: Option<Vec<Vec<Seg>>> }
    StackP { layers: Vec<Layer> }
    ImpedanceP { layer: LayerId, width: Nm, gap: Option<Nm>, target: Option<f64> }
    ZoneP { id: Option<ZoneId>, net: Option<NetName>, layers: Vec<LayerId>, outline: Vec<Pt>, priority: Option<u32>, keepout: Option<bool> }
    StitchP { net: NetName, pitch: Nm, area: Option<Vec<Pt>>, finish: Option<crate::finish::FinishP> }
    TeardropP { enable: bool, nets: Option<Vec<NetName>> }
}
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "board.shape" => parse(v).and_then(|q| shape(next, q)),
        "board.hole" => parse(v).and_then(|q| hole(next, q)),
        "board.outline_path" => parse(v).and_then(|q| outline(next, q)),
        "board.stackup" => parse(v).and_then(|q| stackup(next, q)),
        "board.impedance" => parse(v).and_then(|q| ohms(next, q)),
        "zone.set" => parse(v).and_then(|q| zone(next, q)),
        "pour.stitch" => parse(v).and_then(|q| stitch(next, q, access)),
        "route.teardrops" => parse(v).and_then(|q| teardrops(next, q)),
        _ => return None,
    })
}

/// Drawings on the edge and on copper shape the pours, but the session only watches the other items.
fn expire(b: &mut Board) {
    b.zones.values_mut().for_each(|z| z.filled_at = None);
}
fn shapes_pours(b: &Board, layer: LayerId) -> bool {
    layer == EDGE || kind_of(b, layer) == Some(LayerKind::Copper)
}
fn kind_of(b: &Board, layer: LayerId) -> Option<LayerKind> {
    b.layers.iter().find(|l| l.id == layer).map(|l| l.kind)
}
/// Every net name on the board belongs to a pad; a misspelled one would silently do nothing.
pub(crate) fn known(b: &Board, net: &NetName, field: &str) -> Res<()> {
    let mut pads = b.footprints.values().flat_map(|f| f.nets.values());
    pads.any(|n| n == net).then_some(()).ok_or_else(|| {
        bad(
            field,
            format!("No pad on the board belongs to net {}; see net.list, or run board.update_from_schematic", net.0),
        )
    })
}

type Edge = (Pt, Pt);
fn edges(ring: &[Pt]) -> impl Iterator<Item = Edge> + '_ {
    (0..ring.len()).map(|i| (ring[i], ring[(i + 1) % ring.len()]))
}
/// A place where the rings touch themselves or each other.
fn crossing(rings: &[Vec<Pt>]) -> Option<Pt> {
    let mut all: Vec<(usize, usize, Edge)> = Vec::new();
    for (k, r) in rings.iter().enumerate() {
        all.extend(edges(r).enumerate().map(|(i, e)| (k, i, e)));
    }
    all.sort_by_key(|(_, _, (a, b))| a.x.min(b.x));
    for (n, &(k, i, (a, b))) in all.iter().enumerate() {
        let right = a.x.max(b.x);
        let near = all[n + 1..]
            .iter()
            .take_while(|(_, _, (c, d))| c.x.min(d.x) <= right);
        for &(m, j, (c, d)) in near {
            let len = rings[k].len();
            // Neighbours share one corner; they must not fold back onto each other.
            let fold = |p: Pt, corner: Pt, q: Pt| {
                p == q || strictly_inside(p, corner, q) || strictly_inside(q, corner, p)
            };
            let hit = if k == m && (i + 1) % len == j {
                fold(a, b, d)
            } else if k == m && (j + 1) % len == i {
                fold(c, a, b)
            } else {
                segments_touch(a, b, c, d)
            };
            if hit {
                return Some(c);
            }
        }
    }
    None
}
fn at_mm(p: Pt) -> String {
    format!("({}, {}) mm", p.x.to_mm(), p.y.to_mm())
}
/// A polygon with an area that does not cross itself.
fn check_ring(field: &str, ring: &mut Vec<Pt>) -> Res<()> {
    ring.dedup();
    while ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    if ring.len() < 3 {
        return Err(bad(
            field,
            "The outline needs at least three different points",
        ));
    }
    if let Some(p) = crossing(std::slice::from_ref(ring)) {
        return Err(bad(
            field,
            format!("The outline crosses or touches itself near {}", at_mm(p)),
        ));
    }
    Ok(())
}
fn check_seg(field: &str, s: &Seg) -> Res<(Pt, Pt)> {
    match *s {
        Seg::Line { a, b } if a == b => Err(bad(
            field,
            format!("The line at {} has no length", at_mm(a)),
        )),
        Seg::Arc { a, mid, b } if a == b || cross(a, mid, b) == 0 => Err(bad(
            field,
            format!(
                "The arc at {} needs three points that are not on one line",
                at_mm(a)
            ),
        )),
        Seg::Line { a, b } | Seg::Arc { a, b, .. } => Ok((a, b)),
    }
}
/// The corners of a closed path; arcs become chords.
fn closed(field: &str, path: &[Seg]) -> Res<Vec<Pt>> {
    let ends: Vec<Edge> = path
        .iter()
        .map(|s| check_seg(field, s))
        .collect::<Res<_>>()?;
    let last = ends
        .last()
        .ok_or_else(|| bad(field, "The path is empty"))?
        .1;
    let mut from = last;
    for (i, (a, b)) in ends.iter().enumerate() {
        if *a != from {
            return Err(bad(
                field,
                format!(
                    "The path is not closed: segment {i} starts at {}, but the one before it ends at {}",
                    at_mm(*a),
                    at_mm(from)
                ),
            ));
        }
        from = *b;
    }
    Ok(path
        .iter()
        .flat_map(|s| {
            let mut p = flatten(s);
            p.pop();
            p
        })
        .collect())
}

fn shape(next: &mut Arc<Project>, mut q: ShapeP) -> Res<Value> {
    let b = board(next)?;
    let kind = kind_of(b, q.layer).ok_or_else(|| {
        bad(
            "layer",
            format!(
                "The board has no layer {}; see the layers in project.inspect",
                q.layer.0
            ),
        )
    })?;
    if q.id.is_some_and(|id| !b.drawings.contains_key(&id)) {
        return Err(missing("board drawing"));
    }
    if kind == LayerKind::Dielectric {
        return Err(bad("layer", "Nothing can be drawn on a dielectric layer"));
    }
    let too_big = |v: Nm| v.0 > MAX_POINT;
    let mut width = q.width;
    match &mut q.kind {
        DrawingKind::Seg(s) => {
            check_seg("kind", s)?;
            width = width.or(Some(Nm(match kind {
                LayerKind::Copper => 250_000,
                LayerKind::Edge => 100_000,
                _ => 150_000,
            })));
            if width.is_some_and(|w| w.0 <= 0) {
                return Err(bad("width", "A line needs a width above zero"));
            }
        }
        DrawingKind::Circle { r, .. } => {
            if r.0 <= 0 || too_big(*r) {
                return Err(bad("kind", "The radius must be above zero and at most 1 m"));
            }
            width = width.or(Some(Nm(150_000)));
        }
        DrawingKind::Poly(p) => {
            check_ring("kind", &mut p.outer)?;
            for h in &mut p.holes {
                check_ring("kind", h)?;
            }
            let rings: Vec<_> = std::iter::once(&p.outer).chain(&p.holes).cloned().collect();
            let inside = p.holes.iter().all(|h| in_ring(h[0], &p.outer));
            if !inside || crossing(&rings).is_some() {
                return Err(bad(
                    "kind",
                    "Every hole must lie inside the polygon without touching its edge or another hole",
                ));
            }
        }
        DrawingKind::Text {
            text, height, rot, ..
        } => {
            if kind == LayerKind::Edge {
                return Err(bad(
                    "layer",
                    "Text on the board edge would be cut out of the board; use a silkscreen or copper layer",
                ));
            }
            if text.trim().is_empty()
                || text.chars().count() > 500
                || text.chars().any(char::is_control)
            {
                return Err(bad(
                    "kind",
                    "The text must have 1 to 500 characters on one line",
                ));
            }
            if height.0 <= 0 || too_big(*height) {
                return Err(bad(
                    "kind",
                    "The text height must be above zero and at most 1 m",
                ));
            }
            rot.0 = rot.0.rem_euclid(360_000);
        }
    }
    let width = width.unwrap_or_default();
    if width.0 < 0 || too_big(width) {
        return Err(bad("width", "The width must be from 0 to 1 m"));
    }
    // The default id is 0, not a new one.
    #[allow(clippy::unwrap_or_default)]
    let id = q.id.unwrap_or_else(ShapeId::new);
    let b = board_mut(next)?;
    let new = Drawing {
        layer: q.layer,
        width,
        kind: q.kind,
    };
    let old = b.drawings.insert(id, new);
    if shapes_pours(b, q.layer) || old.is_some_and(|d| shapes_pours(b, d.layer)) {
        expire(b);
    }
    Ok(json!({"id": id}))
}

fn hole(next: &mut Arc<Project>, q: HoleP) -> Res<Value> {
    const MAX: i64 = 100_000_000;
    if !(1..=MAX).contains(&q.drill.0) {
        return Err(bad(
            "drill",
            "The drill must be above zero and at most 100 mm",
        ));
    }
    let size = q.size.unwrap_or(q.drill);
    if size < q.drill || size.0 > MAX {
        return Err(bad(
            "size",
            "The size must be at least the drill and at most 100 mm",
        ));
    }
    let plated = size > q.drill;
    let symbols = next.sheets.values().flat_map(|s| s.symbols.values());
    let mut taken: BTreeSet<String> = symbols.map(|s| s.designator.clone()).collect();
    let b = board_mut(next)?;
    taken.extend(b.footprints.values().map(|f| f.designator.clone()));
    let designator = (1u32..)
        .map(|n| format!("H{n}"))
        .find(|d| !taken.contains(d));
    let square = |v: Nm| Pt { x: v, y: v };
    let pad = Pad {
        margin: Default::default(),
        number: if plated { "1".into() } else { String::new() },
        at: Pt::default(),
        rot: Angle(0),
        size: square(size),
        shape: PadShape::Round,
        drill: Some(Drill {
            size: square(q.drill),
            plated,
        }),
        // Without a ring only the solder mask is opened.
        layers: if plated {
            vec![F_CU, B_CU, F_MASK, B_MASK]
        } else {
            vec![F_MASK, B_MASK]
        },
    };
    let id = FootprintId::new();
    let placed = Placed {
        symbol: None,
        designator: designator.unwrap_or_default(),
        footprint: Footprint {
            name: format!("MountingHole_{}mm", q.drill.to_mm()),
            pads: vec![pad],
            ..Default::default()
        },
        at: q.at,
        rot: Angle(0),
        back: false,
        locked: true,
        nets: Default::default(),
        not_fitted: false,
        value: String::new(),
    };
    b.footprints.insert(id, placed);
    Ok(json!({"id": id}))
}

fn outline(next: &mut Arc<Project>, q: OutlineP) -> Res<Value> {
    let b = board_mut(next)?;
    let mut rings = vec![closed("path", &q.path)?];
    for c in q.cutouts.iter().flatten() {
        rings.push(closed("cutouts", c)?);
    }
    if let Some(p) = crossing(&rings[..1]) {
        return Err(bad(
            "path",
            format!("The board edge crosses or touches itself near {}", at_mm(p)),
        ));
    }
    if let Some(p) = crossing(&rings) {
        return Err(bad(
            "cutouts",
            format!(
                "A cut-out crosses or touches another edge near {}",
                at_mm(p)
            ),
        ));
    }
    for (i, r) in rings.iter().enumerate().skip(1) {
        let within = |k: &usize| in_ring(r[0], &rings[*k]);
        if !within(&0) || (1..rings.len()).filter(|k| *k != i).any(|k| within(&k)) {
            return Err(bad(
                "cutouts",
                "Every cut-out must lie inside the board and outside the other cut-outs",
            ));
        }
    }
    let draw = |s: Seg| Drawing {
        layer: EDGE,
        width: Nm(100_000),
        kind: DrawingKind::Seg(s),
    };
    match q.cutouts {
        Some(c) => {
            b.drawings.retain(|_, d| d.layer != EDGE);
            b.drawings
                .extend(c.into_iter().flatten().map(|s| (ShapeId::new(), draw(s))));
        }
        None => {
            let outside = |d: &&Drawing| match &d.kind {
                DrawingKind::Seg(s) => flatten(s).iter().any(|p| !in_ring(*p, &rings[0])),
                DrawingKind::Circle { c, r } => {
                    !in_ring(*c, &rings[0])
                        || edges(&rings[0]).any(|(a, b)| dist_pt_seg(*c, a, b) <= r.0 as f64)
                }
                DrawingKind::Poly(p) => p.outer.iter().any(|p| !in_ring(*p, &rings[0])),
                DrawingKind::Text { .. } => false,
            };
            if b.drawings
                .values()
                .filter(|d| d.layer == EDGE)
                .any(|d| outside(&d))
            {
                return Err(bad(
                    "path",
                    "An existing cut-out would lie outside the new edge; pass cutouts, or an empty list to remove them",
                ));
            }
        }
    }
    b.outline = q.path.into_iter().map(draw).collect();
    expire(b);
    Ok(json!({}))
}

/// What still uses a copper layer, as "3 tracks, 1 zone".
fn copper_on(b: &Board, layer: LayerId) -> Option<String> {
    let pads = b.footprints.values().flat_map(|f| &f.footprint.pads);
    let counts = [
        (
            "track",
            b.tracks.values().filter(|t| t.layer == layer).count(),
        ),
        (
            "via",
            b.vias
                .values()
                .filter(|v| [v.from, v.to].contains(&layer))
                .count(),
        ),
        (
            "zone",
            b.zones
                .values()
                .filter(|z| z.priority < TEARDROP && z.layers.contains(&layer))
                .count(),
        ),
        (
            "drawing",
            b.drawings.values().filter(|d| d.layer == layer).count(),
        ),
        (
            "pad",
            pads.filter(|p| p.drill.is_none() && p.layers.contains(&layer))
                .count(),
        ),
    ];
    let used = counts.iter().filter(|c| c.1 > 0);
    let text: Vec<_> = used
        .map(|(n, c)| format!("{c} {n}{}", if *c == 1 { "" } else { "s" }))
        .collect();
    (!text.is_empty()).then(|| text.join(", "))
}
/// The kind the fixed technical layer ids stand for.
fn fixed_kind(id: LayerId) -> Option<LayerKind> {
    Some(match id {
        LayerId(0..=31) => LayerKind::Copper,
        F_PASTE | B_PASTE => LayerKind::Paste,
        F_SILK | B_SILK => LayerKind::Silk,
        F_MASK | B_MASK => LayerKind::Mask,
        EDGE => LayerKind::Edge,
        _ => return None,
    })
}
fn stackup(next: &mut Arc<Project>, q: StackP) -> Res<Value> {
    let no = |m: String| Err(bad("layers", m));
    let b = board_mut(next)?;
    let (mut ids, mut names) = (BTreeSet::new(), BTreeSet::new());
    for l in &q.layers {
        let name = l.name.trim();
        if name.is_empty() || name.chars().any(char::is_control) {
            return no(format!("Layer {} needs a name", l.id.0));
        }
        if !ids.insert(l.id) || !names.insert(name) {
            return no(format!("Layer {name} (id {}) is listed twice", l.id.0));
        }
        if fixed_kind(l.id).is_some_and(|k| k != l.kind)
            || (l.kind == LayerKind::Copper && l.id > B_CU)
        {
            return no(format!(
                "{name}: id {} does not fit a {:?} layer; copper uses 0 to 31",
                l.id.0, l.kind
            ));
        }
        let body = matches!(l.kind, LayerKind::Copper | LayerKind::Dielectric);
        if l.thickness.0 < i64::from(body) || l.thickness.0 > 10_000_000 {
            return no(format!(
                "{name}: the thickness must be above zero and at most 10 mm"
            ));
        }
        if l.kind == LayerKind::Dielectric {
            if l.id.0 < 50 {
                return no(format!("{name}: a dielectric needs an id of 50 or above"));
            }
            if !l.epsilon_r.is_some_and(|e| (1.0..=20.0).contains(&e)) {
                return no(format!(
                    "{name}: a dielectric needs an epsilon_r from 1 to 20"
                ));
            }
        }
    }
    let stack: Vec<&Layer> = q
        .layers
        .iter()
        .filter(|l| matches!(l.kind, LayerKind::Copper | LayerKind::Dielectric))
        .collect();
    let cu: Vec<LayerId> = stack
        .iter()
        .filter(|l| l.kind == LayerKind::Copper)
        .map(|l| l.id)
        .collect();
    // Boards are made from two-sided cores, and KiCad cannot open an odd count.
    if ![2, 4, 6, 8].contains(&cu.len()) {
        return no(format!(
            "The board needs 2, 4, 6 or 8 copper layers, not {}",
            cu.len()
        ));
    }
    if cu[0] != F_CU || cu[cu.len() - 1] != B_CU || cu.windows(2).any(|w| w[0] >= w[1]) {
        return no("From top to bottom the copper layers must be id 0, then inner ids from 1 to 30 in rising order, then id 31".into());
    }
    if let Some(w) = stack
        .windows(2)
        .find(|w| w[0].kind == LayerKind::Copper && w[1].kind == LayerKind::Copper)
    {
        return no(format!(
            "There is no dielectric between {} and {}",
            w[0].name, w[1].name
        ));
    }
    if [stack.first(), stack.last()]
        .iter()
        .flatten()
        .any(|l| l.kind == LayerKind::Dielectric)
    {
        return no("A dielectric lies outside the outer copper; use a mask layer there".into());
    }
    let gone = b
        .layers
        .iter()
        .filter(|l| l.kind == LayerKind::Copper && !ids.contains(&l.id));
    let used: Vec<_> = gone
        .filter_map(|l| Some(format!("{} still has {}", l.name, copper_on(b, l.id)?)))
        .collect();
    if !used.is_empty() {
        return Err(CommandError {
            field: Some("layers".into()),
            ..err(
                "in_use",
                format!("{}. Move or delete it first", used.join("; ")),
            )
        });
    }
    // Technical layers that were left out stay: drawings and pads refer to them.
    let first = b
        .layers
        .iter()
        .position(|l| l.kind == LayerKind::Copper)
        .unwrap_or(0);
    let (mut above, mut below) = (Vec::new(), Vec::new());
    for (i, l) in b.layers.iter().enumerate() {
        if matches!(l.kind, LayerKind::Copper | LayerKind::Dielectric) || ids.contains(&l.id) {
            continue;
        }
        if names.contains(l.name.as_str()) {
            return no(format!("The name {} belongs to layer {}", l.name, l.id.0));
        }
        if i < first {
            above.push(l.clone())
        } else {
            below.push(l.clone())
        }
    }
    above.extend(q.layers);
    above.extend(below);
    b.layers = above;
    // Only teardrops whose track is gone can still be on a removed layer.
    let copper = |l: &LayerId| {
        b.layers
            .iter()
            .any(|x| x.id == *l && x.kind == LayerKind::Copper)
    };
    b.zones
        .retain(|_, z| z.priority < TEARDROP || z.layers.iter().all(copper));
    Ok(json!({}))
}

fn ohms(next: &Arc<Project>, q: ImpedanceP) -> Res<Value> {
    copper(next, q.layer)?;
    let line = impedance::Line::new(board(next)?, q.layer).map_err(|e| bad("layer", e))?;
    let round = |v: f64| (v * 100.0).round() / 100.0;
    let z = line.ohms(q.width, q.gap).map_err(|e| bad("width", e))?;
    let mut out = json!({"ohms": round(z), "model": line.model(q.gap)});
    if let Some(t) = q.target {
        out["width_for_target"] = json!(line.width_for(t, q.gap).map_err(|e| bad("target", e))?);
    }
    Ok(out)
}

fn zone(next: &mut Arc<Project>, mut q: ZoneP) -> Res<Value> {
    check_ring("outline", &mut q.outline)?;
    q.layers.sort();
    q.layers.dedup();
    if q.layers.is_empty() {
        return Err(bad("layers", "The zone needs at least one copper layer"));
    }
    for l in &q.layers {
        copper(next, *l).map_err(|e| bad("layers", e.message))?;
    }
    let b = board_mut(next)?;
    let old = match &q.id {
        Some(id) => Some(b.zones.get(id).ok_or_else(|| missing("zone"))?.clone()),
        None => None,
    };
    if old.as_ref().is_some_and(|z| z.priority >= TEARDROP) {
        return Err(bad("id", "This is a teardrop; use route.teardrops"));
    }
    let old = old.as_ref();
    let priority = q.priority.or(old.map(|z| z.priority)).unwrap_or(0);
    if priority >= TEARDROP {
        return Err(bad(
            "priority",
            format!("The priority must be below {TEARDROP}"),
        ));
    }
    let keepout = q.keepout.or(old.map(|z| z.keepout)).unwrap_or(false);
    let net = if keepout {
        if q.net.is_some() {
            return Err(bad("net", "A keepout has no net"));
        }
        None
    } else {
        let net = q.net.or_else(|| old.and_then(|z| z.net.clone()));
        let net = net.ok_or_else(|| bad("net", "A copper zone needs a net"))?;
        known(b, &net, "net")?;
        Some(net)
    };
    #[allow(clippy::unwrap_or_default)]
    let id = q.id.unwrap_or_else(ZoneId::new);
    let zone = Zone {
        net,
        layers: q.layers,
        outline: q.outline,
        priority,
        keepout,
        fill: Default::default(),
        filled_at: None,
    };
    b.zones.insert(id, zone);
    Ok(json!({"id": id}))
}

fn stitch(next: &mut Arc<Project>, mut q: StitchP, access: &Access) -> Res<Value> {
    let finish = crate::finish::given(&q.finish)?;
    let b = board(next)?;
    known(b, &q.net, "net")?;
    if let Some(a) = &mut q.area {
        check_ring("area", a)?;
    }
    let drc = Drc::new(next);
    let via = |at: Pt| {
        let l = drc.limits_for(Some(&q.net), F_CU, at);
        let (size, drill) = l.via.unwrap_or((Nm(800_000), Nm(400_000)));
        let ring = l.annular.unwrap_or_default();
        Via {
            net: Some(q.net.clone()),
            at,
            size: size.max(drill + ring + ring),
            drill,
            from: F_CU,
            to: B_CU,
            locked: false,
            finish,
        }
    };
    let least = via(Pt::default()).drill + cc_drc::HOLE_GAP;
    if q.pitch < least {
        return Err(bad(
            "pitch",
            format!(
                "The pitch must be at least {} mm to keep the holes apart",
                least.to_mm()
            ),
        ));
    }
    let zones = b
        .zones
        .iter()
        .filter(|(_, z)| !z.keepout && z.priority < TEARDROP && z.net.as_ref() == Some(&q.net));
    // Poured afresh: the stored fill may be stale.
    let mut layers: std::collections::BTreeMap<LayerId, Vec<Poly>> = Default::default();
    for (id, z) in zones {
        for l in &z.layers {
            layers
                .entry(*l)
                .or_default()
                .extend(cc_pour::fill(next, *id, *l));
        }
    }
    if layers.len() < 2 {
        return Err(bad(
            "net",
            format!(
                "{} needs zones on at least two copper layers; add them with zone.set or pour.create",
                q.net.0
            ),
        ));
    }
    let fills: Vec<Vec<Copper>> = layers
        .into_values()
        .map(|v| v.into_iter().map(Copper::new).collect())
        .collect();
    let Some(first) = fills.iter().min_by_key(|f| f.len()) else {
        return Ok(json!({"vias": 0}));
    };
    let pts = || first.iter().flat_map(|c| [c.lo, c.hi]);
    let span = |f: fn(Pt) -> Nm| Some((pts().map(f).min()?, pts().map(f).max()?));
    let (Some((x0, x1)), Some((y0, y1))) = (span(|p| p.x), span(|p| p.y)) else {
        return Ok(json!({"vias": 0}));
    };
    // The grid hangs on the origin, so a second run looks at the same places.
    let steps = |a: Nm, b: Nm| a.0.div_euclid(q.pitch.0) + 1..=b.0.div_euclid(q.pitch.0);
    let count = |r: &std::ops::RangeInclusive<i64>| (r.end() - r.start() + 1).max(0);
    let (xs, ys) = (steps(x0, x1), steps(y0, y1));
    if count(&xs).saturating_mul(count(&ys)) > 1_000_000 {
        return Err(bad(
            "pitch",
            "The pitch gives more than a million places; use a larger one",
        ));
    }
    let mut vias: Vec<Via> = Vec::new();
    for y in ys {
        if access.cancel.is_cancelled() {
            return Err(err("cancelled", "Cancelled"));
        }
        for x in xs.clone() {
            let v = via(Pt::new(x * q.pitch.0, y * q.pitch.0));
            let r = v.size.0 as f64 / 2.0;
            let holds = |f: &Vec<Copper>| f.iter().any(|c| c.holds(v.at, r));
            let apart = |o: &Via| {
                cc_geom::dist(o.at, v.at)
                    >= (o.drill + v.drill).0 as f64 / 2.0 + cc_drc::HOLE_GAP.0 as f64
            };
            if q.area.as_ref().is_none_or(|a| in_ring(v.at, a))
                && fills.iter().all(holds)
                && drc.room_for_via(&v)
                && vias.iter().all(apart)
            {
                vias.push(v);
            }
        }
    }
    let n = vias.len();
    board_mut(next)?
        .vias
        .extend(vias.into_iter().map(|v| (ViaId::new(), v)));
    Ok(json!({"vias": n}))
}
/// A filled polygon with its box.
struct Copper {
    p: Poly,
    lo: Pt,
    hi: Pt,
}
impl Copper {
    fn new(p: Poly) -> Self {
        let span = |f: fn(&Pt) -> Nm| {
            let v = || p.outer.iter().map(f);
            (v().min().unwrap_or_default(), v().max().unwrap_or_default())
        };
        let ((x0, x1), (y0, y1)) = (span(|p| p.x), span(|p| p.y));
        Copper {
            lo: Pt { x: x0, y: y0 },
            hi: Pt { x: x1, y: y1 },
            p,
        }
    }
    /// Is the whole disc copper?
    fn holds(&self, c: Pt, r: f64) -> bool {
        c.x >= self.lo.x
            && c.x <= self.hi.x
            && c.y >= self.lo.y
            && c.y <= self.hi.y
            && in_ring(c, &self.p.outer)
            && !self.p.holes.iter().any(|h| in_ring(c, h))
            && std::iter::once(&self.p.outer)
                .chain(&self.p.holes)
                .flat_map(|r| edges(r))
                .all(|(a, b)| dist_pt_seg(c, a, b) >= r)
    }
}

pub(crate) fn teardrops(next: &mut Arc<Project>, q: TeardropP) -> Res<Value> {
    let b = board(next)?;
    for n in q.nets.iter().flatten() {
        known(b, n, "nets")?;
    }
    let ours = |n: &Option<NetName>| {
        q.nets
            .as_ref()
            .is_none_or(|v| n.as_ref().is_some_and(|n| v.contains(n)))
    };
    let is_ours = |z: &Zone| z.priority >= TEARDROP && ours(&z.net);
    let mut rest = next.clone();
    let mut old: Vec<(ZoneId, Zone)> = Vec::new();
    board_mut(&mut rest)?.zones.retain(|id, z| {
        let hit = is_ours(z);
        if hit {
            old.push((*id, z.clone()));
        }
        !hit
    });
    if !q.enable {
        *next = rest;
        return Ok(json!({"count": old.len()}));
    }
    let drops = Drc::new(&rest).teardrops(&ours);
    let count = drops.len();
    let zones = &mut board_mut(&mut rest)?.zones;
    for z in drops {
        // An unchanged teardrop keeps its id and fill, so a second run changes nothing.
        let same = |o: &(ZoneId, Zone)| {
            (&o.1.net, &o.1.layers, &o.1.outline) == (&z.net, &z.layers, &z.outline)
        };
        let (id, z) = match old.iter().position(same) {
            Some(i) => old.swap_remove(i),
            None => (ZoneId::new(), z),
        };
        zones.insert(id, z);
    }
    *next = rest;
    Ok(json!({"count": count}))
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use cc_model::*;
    use serde_json::{Value, json};

    const IN1: LayerId = LayerId(1);
    const IN2: LayerId = LayerId(2);

    fn pt(x: f64, y: f64) -> Value {
        json!(Pt::mm(x, y))
    }
    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Value {
        json!([pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)])
    }
    fn path(p: &[(f64, f64)]) -> Value {
        let seg = |i: usize| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            json!({"Line": {"a": pt(a.0, a.1), "b": pt(b.0, b.1)}})
        };
        (0..p.len()).map(seg).collect()
    }
    fn part(net: &str, x: f64, y: f64, size: Pt, drill: Option<f64>, layers: &[LayerId]) -> Placed {
        let pad = Pad {
            margin: Default::default(),
            number: "1".into(),
            at: Pt::default(),
            rot: Angle(0),
            size,
            shape: PadShape::Rect,
            drill: drill.map(|d| Drill {
                size: Pt::mm(d, d),
                plated: true,
            }),
            layers: layers.to_vec(),
        };
        Placed {
            symbol: None,
            designator: format!("{net}{x}"),
            footprint: Footprint {
                name: "T".into(),
                pads: vec![pad],
                ..Default::default()
            },
            at: Pt::mm(x, y),
            rot: Angle(0),
            back: false,
            locked: false,
            nets: [("1".to_string(), NetName(net.into()))].into(),
            not_fitted: false,
            value: String::new(),
        }
    }
    fn layer(id: u16, name: &str, kind: &str, t: i64) -> Value {
        json!({"id": id, "name": name, "kind": kind, "thickness": t, "epsilon_r": if kind == "Dielectric" { Some(4.4) } else { None }})
    }
    fn four() -> Vec<Value> {
        vec![
            layer(0, "F.Cu", "Copper", 35_000),
            layer(101, "Prepreg 1", "Dielectric", 200_000),
            layer(1, "In1.Cu", "Copper", 17_500),
            layer(102, "Core", "Dielectric", 1_100_000),
            layer(2, "In2.Cu", "Copper", 17_500),
            layer(103, "Prepreg 2", "Dielectric", 200_000),
            layer(31, "B.Cu", "Copper", 35_000),
        ]
    }
    /// 40 x 20 mm board. "S" must cross two walls on the outer layers; "GND" has two pads with holes.
    fn session() -> Session {
        let mut s = Session::new(Project::default());
        s.execute("project.new", &json!({})).unwrap();
        s.execute(
            "board.outline",
            &json!({"width": 40_000_000, "height": 20_000_000}),
        )
        .unwrap();
        let mut p = (**s.project()).clone();
        let b = p.board.as_mut().unwrap();
        let (small, tall) = (Pt::mm(1.2, 1.2), Pt::mm(0.5, 18.6));
        for (i, f) in [
            part("S", 5.0, 10.0, small, None, &[F_CU]),
            part("S", 35.0, 10.0, small, None, &[F_CU]),
            part("GND", 5.0, 4.0, Pt::mm(1.6, 1.6), Some(0.8), &[F_CU, B_CU]),
            part("GND", 35.0, 4.0, Pt::mm(1.6, 1.6), Some(0.8), &[F_CU, B_CU]),
            part("W", 20.0, 10.0, tall, None, &[F_CU]),
            part("V", 22.0, 10.0, tall, None, &[B_CU]),
        ]
        .into_iter()
        .enumerate()
        {
            b.footprints.insert(FootprintId(i as u128 + 1), f);
        }
        Session::new(p)
    }
    fn ok(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p)
            .unwrap_or_else(|e| panic!("{id}: {}", e.message))
    }
    /// The command fails on this field and leaves the project alone.
    fn no(s: &mut Session, id: &str, p: Value, field: &str) -> String {
        let (before, undo) = (s.project().clone(), s.undo_depth());
        let e = s.execute(id, &p).unwrap_err();
        assert_eq!(e.field.as_deref(), Some(field), "{}", e.message);
        assert!(std::sync::Arc::ptr_eq(&before, s.project()) && s.undo_depth() == undo);
        e.message
    }
    fn board(s: &Session) -> &Board {
        s.project().board.as_ref().unwrap()
    }
    fn errors(s: &mut Session) -> Vec<Value> {
        let f = ok(s, "drc.run", json!({}))["findings"].clone();
        let all = f.as_array().unwrap().iter();
        all.filter(|f| f["severity"] == "Error").cloned().collect()
    }

    #[test]
    fn four_layers_from_stackup_to_gerber() {
        let mut s = session();
        ok(&mut s, "board.stackup", json!({"layers": four()}));
        let kept = |l| board(&s).layers.iter().any(|x| x.id == l);
        assert!(kept(F_MASK) && kept(EDGE) && kept(B_SILK) && !kept(LayerId(100)));
        let gnd = json!({"net": "GND", "layers": [1], "outline": rect(0.0, 0.0, 40.0, 20.0)});
        ok(&mut s, "zone.set", gnd);
        ok(&mut s, "pour.fill", json!({}));

        let r = ok(&mut s, "route.auto", json!({}));
        assert_eq!(r["failed"], json!([]));
        let on = |s: &Session, l: LayerId| {
            let t = board(s).tracks.values().filter(|t| t.layer == l);
            t.map(|t| t.net.clone().unwrap().0).collect::<Vec<_>>()
        };
        // The walls leave only the inner layers, and the free one is taken before the plane.
        assert!(on(&s, IN2).contains(&"S".to_string()));
        assert!(on(&s, IN1).is_empty());
        let all = board(&s).tracks.values();
        assert!(
            all.clone().all(|t| t.net != Some(NetName("GND".into()))),
            "GND is already poured"
        );

        ok(&mut s, "route.teardrops", json!({"enable": true}));
        ok(&mut s, "pour.fill", json!({}));
        assert_eq!(errors(&mut s), Vec::<Value>::new());
        let left = cc_net::ratsnest(board(&s));
        assert!(left.is_empty(), "{left:?}");

        let files = cc_fab::gerbers(s.project()).unwrap();
        let text = |n: &str| {
            let f = files
                .iter()
                .find(|f| f.0 == n)
                .unwrap_or_else(|| panic!("no {n}"));
            String::from_utf8(f.1.clone()).unwrap()
        };
        assert!(
            text("copper-L2.gbr").contains("Copper,L2,Inr")
                && text("copper-L2.gbr").contains("G36*")
        );
        assert!(
            text("copper-L3.gbr").contains("Copper,L3,Inr")
                && text("copper-L3.gbr").contains("D01*")
        );
        assert!(text("copper-L4.gbr").contains("Copper,L4,Bot"));
        assert!(text("drill-pth.drl").contains("Plated,1,4,PTH"));
        let pcb = cc_kicad::write_pcb(s.project()).unwrap();
        assert!(pcb.contains("(1 \"In1.Cu\" signal)") && pcb.contains("(layer \"In2.Cu\")"));
        if let Ok(dir) = std::env::var("CC_KEEP_BOARD") {
            std::fs::write(dir, pcb).unwrap();
        }

        // Inner copper protects its layer, with a count.
        let mut two = four();
        two.drain(2..6);
        let m = no(&mut s, "board.stackup", json!({"layers": two}), "layers");
        assert!(
            m.contains("In2.Cu still has ") && m.contains("track"),
            "{m}"
        );
        ok(&mut s, "route.unroute", json!({}));
        let plane = board(&s).zones.iter().find(|z| z.1.layers.contains(&IN1));
        let plane = json!({"items": [{"Zone": plane.unwrap().0}]});
        ok(&mut s, "edit.delete", plane);
        ok(&mut s, "board.stackup", json!({"layers": two}));
        assert!(cc_fab::gerbers(s.project()).unwrap_err().contains("stale"));
    }

    #[test]
    fn stackup_is_checked() {
        let mut s = session();
        let change = |i: usize, k: &str, v: Value| {
            let mut l = four();
            l[i][k] = v;
            json!({"layers": l})
        };
        let mut without = four();
        without.remove(1);
        for (p, want) in [
            (
                json!({"layers": without}),
                "no dielectric between F.Cu and In1.Cu",
            ),
            (json!({"layers": &four()[..2]}), "2, 4, 6 or 8 copper"),
            (change(2, "id", json!(5)), "rising order"),
            (change(0, "id", json!(1)), "twice"),
            (change(1, "epsilon_r", json!(null)), "epsilon_r"),
            (change(1, "thickness", json!(0)), "thickness"),
            (change(1, "id", json!(44)), "does not fit"),
            (change(1, "name", json!("F.Mask")), "belongs to layer"),
        ] {
            let m = no(&mut s, "board.stackup", p, "layers");
            assert!(m.contains(want), "{m}");
        }
    }

    #[test]
    fn shapes_and_text() {
        let mut s = session();
        let line = json!({"Seg": {"Line": {"a": pt(10.0, 2.0), "b": pt(14.0, 2.0)}}});
        let text = |t: &str| json!({"Text": {"at": pt(10.0, 15.0), "text": t, "height": 1_000_000, "rot": 0}});
        let id = ok(
            &mut s,
            "board.shape",
            json!({"layer": 37, "kind": text("REV A")}),
        )["id"]
            .clone();
        let m = no(
            &mut s,
            "board.shape",
            json!({"layer": EDGE, "kind": text("REV A")}),
            "layer",
        );
        assert!(m.contains("cut out"), "{m}");
        no(
            &mut s,
            "board.shape",
            json!({"layer": 99, "kind": line}),
            "layer",
        );
        no(
            &mut s,
            "board.shape",
            json!({"layer": 37, "kind": line, "width": 0}),
            "width",
        );
        no(
            &mut s,
            "board.shape",
            json!({"layer": 37, "kind": text(" ")}),
            "kind",
        );
        let bow = json!({"Poly": {"outer": [pt(1.0, 1.0), pt(3.0, 3.0), pt(3.0, 1.0), pt(1.0, 3.0)], "holes": []}});
        no(
            &mut s,
            "board.shape",
            json!({"layer": 37, "kind": bow}),
            "kind",
        );
        ok(
            &mut s,
            "board.shape",
            json!({"id": id, "layer": 37, "kind": text("REV B")}),
        );
        assert_eq!(board(&s).drawings.len(), 1);
        // A line on copper over a pad is a short, and it makes the pours stale.
        ok(
            &mut s,
            "zone.set",
            json!({"net": "GND", "layers": [0], "outline": rect(0.0, 0.0, 40.0, 20.0)}),
        );
        ok(&mut s, "pour.fill", json!({}));
        let over = json!({"Seg": {"Line": {"a": pt(5.0, 10.0), "b": pt(8.0, 10.0)}}});
        ok(&mut s, "board.shape", json!({"layer": 0, "kind": over}));
        assert!(board(&s).zones.values().all(|z| z.filled_at.is_none()));
        assert!(errors(&mut s).iter().any(|f| f["code"] == "short"));
        ok(&mut s, "edit.undo", json!({}));
        assert!(errors(&mut s).is_empty());
        // So is text: here it crosses the pad at (5, 10).
        let kind =
            json!({"Text": {"at": pt(5.0, 10.0), "text": "REV A", "height": 2_000_000, "rot": 0}});
        ok(&mut s, "board.shape", json!({"layer": 0, "kind": kind}));
        assert!(errors(&mut s).iter().any(|f| f["code"] == "short"));
    }

    #[test]
    fn holes() {
        let mut s = session();
        let at = pt(20.0, 0.0);
        no(
            &mut s,
            "board.hole",
            json!({"at": at, "drill": 3_200_000, "size": 3_000_000}),
            "size",
        );
        ok(
            &mut s,
            "board.hole",
            json!({"at": pt(12.0, 15.0), "drill": 3_200_000}),
        );
        ok(
            &mut s,
            "board.hole",
            json!({"at": pt(30.0, 15.0), "drill": 3_200_000, "size": 6_000_000}),
        );
        let holes: Vec<_> = board(&s).footprints.values().filter(|f| f.locked).collect();
        let plated = |i: usize| holes[i].footprint.pads[0].drill.as_ref().unwrap().plated;
        assert_eq!((holes[0].designator.as_str(), plated(0)), ("H1", false));
        assert_eq!((holes[1].designator.as_str(), plated(1)), ("H2", true));
        assert_eq!(errors(&mut s), Vec::<Value>::new());
        let files = cc_fab::gerbers(s.project()).unwrap();
        let npth = &files.iter().find(|f| f.0 == "drill-npth.drl").unwrap().1;
        assert!(String::from_utf8_lossy(npth).contains("C3.200000"));
    }

    #[test]
    fn board_shape_with_cutouts() {
        let mut s = session();
        let l = [
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 30.0),
            (20.0, 30.0),
            (20.0, 20.0),
            (0.0, 20.0),
        ];
        let slot = path(&[(25.0, 22.0), (30.0, 22.0), (30.0, 26.0), (25.0, 26.0)]);
        ok(
            &mut s,
            "board.outline_path",
            json!({"path": path(&l), "cutouts": [slot]}),
        );
        let cuts = |s: &Session| {
            board(s)
                .drawings
                .values()
                .filter(|d| d.layer == EDGE)
                .count()
        };
        assert_eq!((board(&s).outline.len(), cuts(&s)), (6, 4));
        // Kept when left out, but not outside the new edge.
        ok(&mut s, "board.outline_path", json!({"path": path(&l)}));
        assert_eq!(cuts(&s), 4);
        let small = path(&[(0.0, 0.0), (24.0, 0.0), (24.0, 20.0), (0.0, 20.0)]);
        assert!(
            no(&mut s, "board.outline_path", json!({"path": small}), "path").contains("cut-out")
        );
        let mut open = path(&l);
        open.as_array_mut().unwrap().pop();
        assert!(
            no(&mut s, "board.outline_path", json!({"path": open}), "path").contains("not closed")
        );
        let bow = path(&[(0.0, 0.0), (10.0, 10.0), (10.0, 0.0), (0.0, 10.0)]);
        assert!(no(&mut s, "board.outline_path", json!({"path": bow}), "path").contains("crosses"));
        let back = path(&[(0.0, 0.0), (10.0, 0.0), (5.0, 0.0), (5.0, 5.0)]);
        assert!(
            no(&mut s, "board.outline_path", json!({"path": back}), "path").contains("crosses")
        );
        for cut in [
            path(&[(35.0, 5.0), (45.0, 5.0), (45.0, 9.0), (35.0, 9.0)]),
            path(&[(5.0, 25.0), (9.0, 25.0), (9.0, 28.0)]),
        ] {
            no(
                &mut s,
                "board.outline_path",
                json!({"path": path(&l), "cutouts": [cut]}),
                "cutouts",
            );
        }
        // Rounded end, as two lines and an arc.
        let arc = json!({"Arc": {"a": pt(30.0, 0.0), "mid": pt(40.0, 10.0), "b": pt(30.0, 20.0)}});
        let line =
            |a: (f64, f64), b: (f64, f64)| json!({"Line": {"a": pt(a.0, a.1), "b": pt(b.0, b.1)}});
        let round = json!([
            line((0.0, 0.0), (30.0, 0.0)),
            arc,
            line((30.0, 20.0), (0.0, 20.0)),
            line((0.0, 20.0), (0.0, 0.0))
        ]);
        ok(
            &mut s,
            "board.outline_path",
            json!({"path": round, "cutouts": []}),
        );
        assert_eq!((board(&s).outline.len(), cuts(&s)), (4, 0));
    }

    #[test]
    fn zones_are_set_and_changed() {
        let mut s = session();
        let area = rect(1.0, 1.0, 10.0, 10.0);
        let id = ok(
            &mut s,
            "zone.set",
            json!({"net": "GND", "layers": [0, 31], "outline": area, "priority": 3}),
        )["id"]
            .clone();
        ok(
            &mut s,
            "zone.set",
            json!({"id": id, "layers": [0], "outline": area}),
        );
        let z = board(&s).zones.values().next().unwrap();
        assert_eq!(
            (z.priority, &z.net, &z.layers[..]),
            (3, &Some(NetName("GND".into())), &[F_CU][..])
        );
        ok(
            &mut s,
            "zone.set",
            json!({"layers": [0], "outline": area, "keepout": true}),
        );
        no(
            &mut s,
            "zone.set",
            json!({"layers": [0], "outline": area}),
            "net",
        );
        no(
            &mut s,
            "zone.set",
            json!({"net": "nope", "layers": [0], "outline": area}),
            "net",
        );
        no(
            &mut s,
            "zone.set",
            json!({"net": "GND", "layers": [37], "outline": area}),
            "layers",
        );
        no(
            &mut s,
            "zone.set",
            json!({"net": "GND", "layers": [0], "outline": area, "priority": cc_drc::TEARDROP}),
            "priority",
        );
        let bow = json!([pt(0.0, 0.0), pt(5.0, 5.0), pt(5.0, 0.0), pt(0.0, 5.0)]);
        no(
            &mut s,
            "zone.set",
            json!({"net": "GND", "layers": [0], "outline": bow}),
            "outline",
        );
    }

    #[test]
    fn stitching_is_repeatable_and_clean() {
        let mut s = session();
        ok(
            &mut s,
            "zone.set",
            json!({"net": "GND", "layers": [0], "outline": rect(0.0, 0.0, 40.0, 20.0)}),
        );
        no(
            &mut s,
            "pour.stitch",
            json!({"net": "GND", "pitch": 2_000_000}),
            "net",
        );
        ok(
            &mut s,
            "zone.set",
            json!({"net": "GND", "layers": [31], "outline": rect(0.0, 0.0, 40.0, 20.0)}),
        );
        no(
            &mut s,
            "pour.stitch",
            json!({"net": "GND", "pitch": 300_000}),
            "pitch",
        );
        // In the way: a foreign track on the back, a keepout, a hole.
        let track = json!({"layer": 31, "net": "S", "path": [pt(4.0, 14.0), pt(16.0, 14.0)]});
        ok(&mut s, "route.track", track);
        ok(
            &mut s,
            "zone.set",
            json!({"layers": [0], "outline": rect(24.0, 12.0, 30.0, 18.0), "keepout": true}),
        );
        ok(
            &mut s,
            "board.hole",
            json!({"at": pt(12.0, 6.0), "drill": 3_000_000}),
        );
        let part = json!({"net": "GND", "pitch": 2_000_000, "area": rect(1.0, 1.0, 9.0, 9.0)});
        let some = ok(&mut s, "pour.stitch", part)["vias"].as_u64().unwrap();
        assert!(some > 3);
        let more = ok(
            &mut s,
            "pour.stitch",
            json!({"net": "GND", "pitch": 2_000_000}),
        );
        assert!(more["vias"].as_u64().unwrap() > 40, "{more}");
        ok(&mut s, "pour.fill", json!({}));
        assert_eq!(errors(&mut s), Vec::<Value>::new());
        let again = ok(
            &mut s,
            "pour.stitch",
            json!({"net": "GND", "pitch": 2_000_000}),
        );
        assert_eq!(again["vias"], 0);
        // The pads at (5, 4) and (35, 4) are 1.6 mm wide.
        let far = |v: &Via| {
            [5.0, 35.0]
                .iter()
                .all(|x| cc_geom::dist(v.at, Pt::mm(*x, 4.0)) > 1.1e6)
        };
        assert!(board(&s).vias.values().all(far));
    }

    #[test]
    fn teardrops_come_and_go() {
        let mut s = session();
        let track = json!({"layer": 0, "net": "S", "path": [pt(5.0, 10.0), pt(12.0, 10.0)]});
        ok(&mut s, "route.track", track);
        ok(
            &mut s,
            "route.via",
            json!({"at": pt(12.0, 10.0), "net": "S"}),
        );
        let plain = cc_fab::gerbers(s.project()).unwrap();
        assert_eq!(
            ok(&mut s, "route.teardrops", json!({"enable": true}))["count"],
            2
        );
        assert!(cc_fab::gerbers(s.project()).is_err(), "not filled yet");
        ok(&mut s, "pour.fill", json!({}));
        assert_eq!(errors(&mut s), Vec::<Value>::new());
        let with = cc_fab::gerbers(s.project()).unwrap();
        let regions = |f: &[(String, Vec<u8>)]| {
            let top = f.iter().find(|f| f.0 == "copper-L1.gbr").unwrap();
            String::from_utf8_lossy(&top.1).matches("G36*").count()
        };
        assert_eq!(regions(&with), regions(&plain) + 2);
        // A second run is no change at all.
        let undo = s.undo_depth();
        ok(&mut s, "route.teardrops", json!({"enable": true}));
        assert_eq!(s.undo_depth(), undo);
        no(
            &mut s,
            "route.teardrops",
            json!({"enable": true, "nets": ["nope"]}),
            "nets",
        );
        assert_eq!(
            ok(
                &mut s,
                "route.teardrops",
                json!({"enable": false, "nets": ["GND"]})
            )["count"],
            0
        );
        assert_eq!(
            ok(&mut s, "route.teardrops", json!({"enable": false}))["count"],
            2
        );
        assert!(board(&s).zones.is_empty());
        assert_eq!(cc_fab::gerbers(s.project()).unwrap(), plain);
    }

    #[test]
    fn impedance_from_the_stack() {
        let mut s = session();
        ok(&mut s, "board.stackup", json!({"layers": four()}));
        let undo = s.undo_depth();
        let r = ok(
            &mut s,
            "board.impedance",
            json!({"layer": 0, "width": 350_000, "target": 50.0}),
        );
        assert!((r["ohms"].as_f64().unwrap() - 50.0).abs() < 5.0, "{r}");
        let w = r["width_for_target"].as_i64().unwrap();
        let back = ok(&mut s, "board.impedance", json!({"layer": 0, "width": w}));
        assert_eq!(back["ohms"], 50.0);
        let pair = ok(
            &mut s,
            "board.impedance",
            json!({"layer": 1, "width": 150_000, "gap": 200_000}),
        );
        assert!(pair["model"].as_str().unwrap().contains("stripline"));
        assert_eq!(s.undo_depth(), undo);
        no(
            &mut s,
            "board.impedance",
            json!({"layer": 37, "width": 1}),
            "layer",
        );
        no(
            &mut s,
            "board.impedance",
            json!({"layer": 0, "width": 1}),
            "width",
        );
        no(
            &mut s,
            "board.impedance",
            json!({"layer": 0, "width": 300_000, "target": 5000.0}),
            "target",
        );
    }
}
