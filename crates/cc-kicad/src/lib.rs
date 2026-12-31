//! KiCad formats; written only from published documentation.
mod dru;
mod footprint;
mod import;
mod pcb;
mod sch;
mod sexp;
mod symbol;
use cc_fab::common;
use cc_model::*;
use common::bridged;
pub use dru::{judged_whole, own_rules, write_rules};
pub use footprint::{pad_count, parse_footprint};
pub use import::{Host, Import, NetPins, clean, escape, import};
use sexp::S;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
pub use symbol::{SymbolHeader, parse_symbol, parse_symbols, symbol_headers};

/// KiCad 8 layer numbers; the cc-model constants use them too. 0..=31 are copper.
const TECH: [&str; 27] = [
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
    "User.1",
    "User.2",
    "User.3",
    "User.4",
    "User.5",
    "User.6",
    "User.7",
    "User.8",
    "User.9",
];
/// Zones from this priority on are teardrops; the same number as `cc_drc::TEARDROP`, which this crate cannot see.
const TEARDROP: u32 = 1_000_000;
/// A rule area that bans nothing.
const ZONE_FREE: &str = "(keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed))";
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
    layer_id(name).into_iter().collect()
}
fn layer_id(name: &str) -> Option<LayerId> {
    let inner = || name.strip_prefix("In")?.strip_suffix(".Cu")?.parse().ok();
    Some(match name {
        "F.Cu" => F_CU,
        "B.Cu" => B_CU,
        _ => match TECH.iter().position(|t| *t == name) {
            Some(i) => LayerId(i as u16 + 32),
            None => LayerId(inner().filter(|n| (1..=30).contains(n))?),
        },
    })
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
    let mut out = Vec::new();
    for p in s.need("pts")?.items() {
        match p.head() {
            "xy" => out.push(p.pt()?),
            "arc" => out.extend(footprint::arc(
                p.pt_of("start")?,
                p.pt_of("mid")?,
                p.pt_of("end")?,
            )),
            _ => {}
        }
    }
    Ok(out)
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
fn corners(a: Pt, b: Pt) -> Vec<Pt> {
    vec![a, Pt { x: b.x, y: a.y }, b, Pt { x: a.x, y: b.y }]
}
fn filled(s: &S) -> bool {
    s.get("fill").is_some_and(|f| {
        let v = f.get("type").unwrap_or(f).arg(1);
        matches!(v, "yes" | "solid" | "outline")
    })
}
/// Shared body for symbol, footprint and pad drawings; an unknown item returns empty.
fn graphic(s: &S) -> Result<Vec<DrawingKind>, String> {
    let filled = filled(s);
    Ok(match s.head() {
        "polyline" if !filled => lines(&points(s)?),
        "polyline" | "fp_poly" | "gr_poly" => ring(points(s)?, filled),
        "fp_line" | "gr_line" => lines(&[s.pt_of("start")?, s.pt_of("end")?]),
        "rectangle" | "fp_rect" | "gr_rect" => {
            let (a, b) = (s.pt_of("start")?, s.pt_of("end")?);
            ring(corners(a, b), filled)
        }
        "arc" | "fp_arc" | "gr_arc" => vec![DrawingKind::Seg(Seg::Arc {
            a: s.pt_of("start")?,
            mid: s.pt_of("mid")?,
            b: s.pt_of("end")?,
        })],
        "circle" | "fp_circle" | "gr_circle" => {
            let c = s.pt_of("center")?;
            let r = match s.get("radius") {
                Some(r) => Nm::mm(r.num(1)?),
                None => Nm(cc_geom::dist(c, s.pt_of("end")?).round() as i64),
            };
            vec![DrawingKind::Circle { c, r }]
        }
        "bezier" | "fp_curve" | "gr_curve" => match points(s)?.as_slice() {
            &[a, b, c, d] => lines(&bezier([a, b, c, d])),
            _ => vec![],
        },
        "text_box" => match (s.pt_of("at"), s.pt_of("size")) {
            (Ok(a), Ok(size)) => ring(corners(a, a + size), false),
            _ => vec![],
        },
        _ => vec![],
    })
}
fn bezier(p: [Pt; 4]) -> Vec<Pt> {
    let at = |i: i32| {
        let t = f64::from(i) / 16.0;
        let u = 1.0 - t;
        let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
        let sum = |f: fn(&Pt) -> i64| -> i64 {
            let v: f64 = p.iter().zip(k).map(|(p, k)| f(p) as f64 * k).sum();
            v.round() as i64
        };
        Pt::new(sum(|p| p.x.0), sum(|p| p.y.0))
    };
    (0..=16).map(at).collect()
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

/// `(hide yes)`, or the bare word in older files; for texts it may stand in the effects.
fn hidden(s: &S) -> bool {
    let own = |s: &S| {
        s.items().iter().any(|i| i.text() == "hide")
            || s.get("hide").is_some_and(|h| h.arg(1) != "no")
    };
    own(s) || s.get("effects").is_some_and(own)
}
/// Texts are centred in the model. `down`: 1 if y points down in the file, otherwise -1.
fn text(s: &S, words: &str, rot: Angle, down: i64) -> Result<Option<DrawingKind>, String> {
    if words.trim().is_empty() || hidden(s) {
        return Ok(None);
    }
    let effects = s.get("effects");
    let size = effects
        .and_then(|e| e.get("font"))
        .and_then(|f| f.get("size"));
    let height = Nm::mm(size.map_or(Ok(1.27), |v| v.num(1))?);
    let side = |name| {
        let j = effects.and_then(|e| e.get("justify"));
        i64::from(j.is_some_and(|j| j.items().iter().any(|i| i.text() == name)))
    };
    // shortcut: a character counts as 0.8 of its height; measure the font when justified texts look misplaced
    let half = height.0 * 2 / 5 * words.chars().count().min(1000) as i64;
    let seen = 1 - 2 * side("mirror");
    let shift = Pt::new(
        (side("left") - side("right")) * half * seen,
        (side("top") - side("bottom")) * height.0 / 2,
    );
    let shift = cc_geom::place(shift, Pt::default(), rot, false);
    Ok(Some(DrawingKind::Text {
        at: s.pt_of("at")? + Pt::new(shift.x.0, shift.y.0 * down),
        text: words.into(),
        height,
        rot,
    }))
}

/// The entries of a `sym-lib-table` or `fp-lib-table` as (type, path); switched-off ones are left out.
pub fn library_table(s: &str) -> Result<Vec<(String, String)>, String> {
    let root = sexp::parse(s)?;
    if !matches!(root.head(), "sym_lib_table" | "fp_lib_table") {
        return Err("not a KiCad library table".into());
    }
    let word = |l: &S, key: &str| l.get(key).map_or("", |v| v.arg(1)).to_string();
    let used = root.all("lib").filter(|l| l.get("disabled").is_none());
    Ok(used.map(|l| (word(l, "type"), word(l, "uri"))).collect())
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

/// Solder mask and filling of a via as KiCad 10 writes them; older versions cannot read these.
fn finish(d: ViaDone) -> String {
    let yes = |v: bool| if v { "yes" } else { "no" };
    let [front, back] = d.open.map(|open| yes(!open));
    let plugged = yes(d.hole == Hole::Plugged);
    format!(
        " (tenting (front {front}) (back {back})) (plugging (front {plugged}) (back {plugged})) (capping {}) (filling {})",
        yes(d.hole == Hole::Capped),
        yes(matches!(d.hole, Hole::Capped | Hole::Filled))
    )
}
/// KiCad 8 format (20240108). Up-to-date zone fills are written too.
/// The thickness of the board in mm and its layers from top to bottom.
fn stackup(b: &Board) -> Result<(f64, String), String> {
    let part = |l: &&Layer| {
        matches!(
            l.kind,
            LayerKind::Copper | LayerKind::Dielectric | LayerKind::Mask
        )
    };
    let stack: Vec<&Layer> = b.layers.iter().filter(part).collect();
    let total: i64 = stack.iter().map(|l| l.thickness.0).sum();
    if !stack.iter().any(|l| l.kind == LayerKind::Dielectric) || total <= 0 {
        return Ok((1.6, String::new()));
    }
    let mut out = String::from(" (stackup\n");
    let mut sheets = 0;
    for l in stack {
        let (name, kind) = match l.kind {
            LayerKind::Dielectric => {
                sheets += 1;
                (format!("dielectric {sheets}"), "core")
            }
            LayerKind::Mask if l.id == F_MASK => (layer_name(l.id)?, "Top Solder Mask"),
            LayerKind::Mask => (layer_name(l.id)?, "Bottom Solder Mask"),
            _ => (layer_name(l.id)?, "copper"),
        };
        let _ = write!(
            out,
            "(layer {} (type {}) (thickness {})",
            q(&name),
            q(kind),
            l.thickness.to_mm()
        );
        if l.kind == LayerKind::Dielectric {
            let _ = write!(out, " (material {})", q(&l.name));
        }
        if let Some(e) = l.epsilon_r {
            let _ = write!(out, " (epsilon_r {e})");
        }
        out.push_str(")\n");
    }
    out.push(')');
    Ok((Nm(total).to_mm(), out))
}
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
    let (thickness, stackup) = stackup(b)?;
    let mut o = format!(
        "(kicad_pcb (version 20240108) (generator \"circuitcraft\") (generator_version \"8.0\")\n(general (thickness {thickness}))\n(paper \"A4\")\n(layers\n",
    );
    let mut copper = BTreeSet::from([F_CU, B_CU]);
    copper.extend(
        b.layers
            .iter()
            .filter(|l| l.kind == LayerKind::Copper)
            .map(|l| l.id),
    );
    for l in copper.iter().copied().chain((32..59).map(LayerId)) {
        let kind = if l.0 < 32 { "signal" } else { "user" };
        let _ = writeln!(o, "({} {} {kind})", l.0, q(&layer_name(l)?));
    }
    let usual = b.finish.vias.done();
    let vias = if b.finish.vias.is_default() {
        String::new()
    } else {
        finish(usual)
    };
    let _ = write!(
        o,
        ")\n(setup{stackup} (pad_to_mask_clearance 0){vias})\n(net 0 \"\")\n"
    );
    let rules = p.via_rules();
    for (n, i) in &nets {
        let _ = writeln!(o, "(net {i} {})", q(n));
    }
    let absent = cc_fab::not_fitted(p);
    for (id, at) in common::designators(b) {
        if let Some(f) = b.footprints.get(&id) {
            let fitted = cc_fab::is_fitted(f, &absent);
            footprint(&mut o, f, at, &nets, value(p, f), fitted)?;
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
        // In this version of the format a via without words has an empty hole, whatever the board says.
        let done = rules.of(v);
        let finish = if done == usual && usual.hole == Hole::Empty {
            String::new()
        } else {
            finish(done)
        };
        let _ = writeln!(
            o,
            "(via{} (at {}) (size {}) (drill {}) (layers {} {}){}{} (net {}))",
            if through { "" } else { " blind" },
            xy(v.at),
            v.size.to_mm(),
            v.drill.to_mm(),
            q(&layer_name(v.from)?),
            q(&layer_name(v.to)?),
            lock(v.locked),
            finish,
            net(&v.net)
        );
    }
    for z in b.zones.values() {
        let layers: Result<Vec<_>, _> = z.layers.iter().map(|l| layer_name(*l)).collect();
        let layers: Vec<_> = layers?.iter().map(|l| q(l)).collect();
        // A teardrop only works if it is joined to its pad without thermal gaps.
        // Marked as one, it may overlap other teardrops and pours.
        let (solid, attr) = if z.priority >= TEARDROP {
            (" yes", " (attr (teardrop (type padvia)))")
        } else {
            ("", "")
        };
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
            "(zone (net {}) (net_name {}) (layers {}) (hatch edge 0.5) (priority {}){attr} (connect_pads{solid} (clearance 0)) (min_thickness 0.25) (filled_areas_thickness no) {body} (polygon {}){fill})",
            net(&z.net),
            q(z.net.as_ref().map_or("", |n| &n.0)),
            layers.join(" "),
            z.priority,
            pts(&z.outline)
        );
    }
    o += &dru::write_areas(p, &copper)?;
    o.push_str(")\n");
    Ok(o)
}

/// The value of the symbol, or the footprint's name for a part that has none.
fn value<'a>(p: &'a Project, f: &'a Placed) -> &'a str {
    let symbol = f.symbol.as_ref();
    let symbol = symbol.and_then(|id| p.sheets.values().find_map(|s| s.symbols.get(id)));
    symbol
        .and_then(|s| {
            let part = || p.parts.get(&s.part)?.fields.get("value");
            s.fields.get("value").or_else(part)
        })
        .or_else(|| Some(&f.value).filter(|v| !v.is_empty()))
        .map_or(&f.footprint.name, |v| v)
}
/// The size of the round anchor of a custom pad. KiCad shrinks the mask opening by half of it at most, so it is as large as
/// the copper allows. It is copper too: the hole hides it, a smaller one than the hole would hide the hole in plots.
fn anchor(p: &Pad, ring: &[Pt]) -> Nm {
    let o = Pt::default();
    let edges = ring.iter().zip(ring.iter().cycle().skip(1));
    let near = edges.map(|(a, b)| cc_geom::dist_pt_seg(o, *a, *b));
    let near = near.fold(f64::MAX, f64::min) as i64;
    // A micrometre off the edge, so that nothing is left over where they would touch.
    let room = match cc_geom::in_ring(o, ring) {
        true => 2 * (near - 1_000).max(0),
        false => 0,
    };
    let hole = p.drill.as_ref().map_or(0, |d| d.size.x.min(d.size.y).0);
    Nm(room.max(hole).max(1_000))
}
/// KiCad has no margins for a pad without copper, and cannot shrink every free shape by them as we do; then the openings
/// are pads of their own, as large as they are.
fn apart(p: &Pad) -> Vec<Cow<'_, Pad>> {
    let m = p.margin;
    let bare = !p.layers.iter().any(|l| *l <= B_CU);
    let differs = |l: &LayerId| match (*l, &p.shape) {
        (F_MASK | B_MASK, _) if bare => m.mask.0 != 0,
        (F_PASTE | B_PASTE, _) if bare => m.paste.0 != 0 || m.paste_ratio != 0.0,
        (F_MASK | B_MASK, PadShape::Polygon(ring)) => m.mask.0 < -anchor(p, ring).0 / 2,
        (F_PASTE | B_PASTE, PadShape::Polygon(_)) => m.paste_ratio != 0.0,
        _ => false,
    };
    let (own, rest): (Vec<LayerId>, Vec<LayerId>) = p.layers.iter().partition(|l| differs(l));
    if own.is_empty() {
        return vec![Cow::Borrowed(p)];
    }
    let mut out = Vec::new();
    if !rest.is_empty() || p.drill.is_some() {
        out.push(Cow::Owned(Pad {
            layers: rest,
            ..p.clone()
        }));
    }
    for layer in own {
        for piece in common::opening(p, layer) {
            if !matches!(piece.shape, PadShape::Polygon(_)) {
                out.push(Cow::Owned(Pad {
                    number: String::new(),
                    drill: None,
                    layers: vec![layer],
                    margin: PadMargin::default(),
                    ..piece.into_owned()
                }));
                continue;
            }
            let ring = common::outline(&piece);
            let c = footprint::inner_point(&ring);
            out.push(Cow::Owned(Pad {
                number: String::new(),
                at: cc_geom::place(c, p.at, p.rot, false),
                shape: PadShape::Polygon(ring.into_iter().map(|q| q - c).collect()),
                drill: None,
                layers: vec![layer],
                margin: PadMargin::default(),
                ..piece.into_owned()
            }));
        }
    }
    out
}
fn footprint(
    o: &mut String,
    f: &Placed,
    label: Pt,
    nets: &BTreeMap<&str, usize>,
    value: &str,
    fitted: bool,
) -> Result<(), String> {
    // In the file, items on the back are already mirrored; the pad angle is absolute. KiCad turns a part over top to
    // bottom, the model left to right: half a turn more. 3D bodies depend on it.
    let file_rot = f.rot.0 + if f.back { 180_000 } else { 0 };
    let side = |l: LayerId| if f.back { flip(l) } else { l };
    let local = |p: Pt| if f.back { Pt::new(p.x.0, -p.y.0) } else { p };
    let turn = |a: i32| if f.back { -a } else { a };
    let mirror = if f.back { " (justify mirror)" } else { "" };
    let _ = writeln!(
        o,
        "(footprint {}{} (layer {}) (at {} {})",
        q(&f.footprint.name),
        if f.locked { " (locked yes)" } else { "" },
        q(&layer_name(side(F_CU))?),
        xy(f.at),
        deg(file_rot)
    );
    let top = f.footprint.pads.iter().map(|p| p.at.y.0 - p.size.y.0 / 2);
    let above = Pt::new(0, top.min().unwrap_or(0) - 1_000_000);
    // Positions are relative to the turned part, text angles are absolute.
    let label = cc_geom::place(label - f.at, Pt::default(), Angle(-file_rot), false);
    let size = common::HEIGHT.to_mm();
    for (key, val, layer, at, turn) in [
        ("Reference", f.designator.as_str(), F_SILK, label, 0),
        ("Value", value, LayerId(49), local(above), f.rot.0),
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
    let more = match fitted {
        // As in our own list of positions.
        false => " exclude_from_pos_files dnp",
        true if cc_fab::bare(f) => " exclude_from_pos_files exclude_from_bom",
        true => "",
    };
    let kind = if tht { "through_hole" } else { "smd" };
    let _ = writeln!(o, "(attr {kind}{more})");
    for d in &f.footprint.drawings {
        let mut d = d.clone();
        map_pts(&mut d.kind, local);
        if let DrawingKind::Text { rot, .. } = &mut d.kind {
            rot.0 = turn(rot.0);
        }
        *o += &drawing(&d, "fp", side(d.layer), f.rot.0)?;
    }
    for p in f.footprint.pads.iter().flat_map(apart) {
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
                let d = anchor(&p, v);
                size = Pt { x: d, y: d };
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
        for l in p.layers.iter().copied() {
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
        let m = p.margin;
        let mut margin = String::new();
        for (key, v) in [
            ("solder_mask_margin", m.mask.to_mm()),
            ("solder_paste_margin", m.paste.to_mm()),
            ("solder_paste_margin_ratio", m.paste_ratio),
        ] {
            if v != 0.0 {
                let _ = write!(margin, " ({key} {v})");
            }
        }
        let _ = writeln!(
            o,
            "(pad {} {kind} {shape} (at {} {}) (size {}){drill} (layers {}){extra}{margin}{net})",
            q(&p.number),
            xy(local(p.at)),
            deg(file_rot + turn(p.rot.0)),
            xy(size),
            layers.join(" ")
        );
    }
    for m in &f.footprint.models {
        let xyz = |v: [f64; 3]| format!("(xyz {} {} {})", v[0], v[1], v[2]);
        let _ = writeln!(
            o,
            "(model {} (offset {}) (scale {}) (rotate {}))",
            q(&m.path),
            xyz(m.offset),
            xyz(m.scale),
            xyz(m.rotate)
        );
    }
    o.push_str(")\n");
    Ok(())
}

#[cfg(test)]
mod tests;
