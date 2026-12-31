//! Boards (`.kicad_pcb`).
use crate::dru::Named;
use crate::import::{Log, clean, expand};
use crate::sexp::{self, S};
use crate::{TEARDROP, angle, flip, footprint, hidden, layer_id, layer_ids, map_pts, points};
use cc_fab::common::bridged;
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(crate) struct Read {
    pub board: Board,
    /// "/<sheet uuid>/<symbol uuid>" of the symbol of each footprint.
    pub links: Vec<(FootprintId, String)>,
    /// Marked as not fitted.
    pub absent: Vec<FootprintId>,
    pub info: BTreeMap<String, String>,
    /// For the custom rules.
    pub areas: Vec<Named>,
}
/// Net numbers of formats before KiCad 10, which has only names.
struct Nets<'a>(HashMap<&'a str, &'a str>);
impl Nets<'_> {
    fn of(&self, s: &S) -> Option<NetName> {
        let net = s.get("net")?;
        let name = match net.arg(2) {
            "" => self.0.get(net.arg(1)).copied().unwrap_or(net.arg(1)),
            name => name,
        };
        let name = if self.0.is_empty() || self.0.contains_key(net.arg(1)) || !net.arg(2).is_empty()
        {
            name
        } else {
            ""
        };
        (!name.is_empty()).then(|| NetName(clean(name)))
    }
}
fn locked(s: &S) -> bool {
    s.items().iter().any(|i| i.text() == "locked")
        || s.get("locked").is_some_and(|l| l.arg(1) != "no")
}
/// Solder mask and filling of a via, or in `setup` those of the board. The file format's description leaves these out;
/// what they mean was found with files saved by KiCad 9 and 10. A word such as `(tenting front)` names what is covered.
fn finish(s: &S, board: Option<ViaFinish>, inherits: bool, log: &mut Log) -> ViaFinish {
    let side = |k: &str, side: &str| -> Option<bool> {
        let g = s.get(k)?;
        match g.get(side) {
            Some(v) if v.arg(1) == "none" => None,
            Some(v) => Some(v.arg(1) != "no"),
            None if g.items().iter().any(|i| i.text() == side) => Some(true),
            // On a via, what is not named is as on the board.
            None => board.is_none().then_some(false),
        }
    };
    let cover =
        |name| side("tenting", name).map(|yes| if yes { Cover::Covered } else { Cover::Open });
    let both = |k: &str| [side(k, "front"), side(k, "back")].contains(&Some(true));
    let yes = |k: &str| s.get(k).is_some_and(|v| v.arg(1) == "yes");
    if both("covering") {
        log.note("second cover of solder mask on vias is not kept", "");
    }
    let hole = match () {
        () if yes("capping") => Hole::Capped,
        () if yes("filling") => Hole::Filled,
        () if both("plugging") => Hole::Plugged,
        () => Hole::Empty,
    };
    let sides = ["front", "back"].map(|n| side("plugging", n).is_some());
    let told = |k: &str| s.get(k).is_some_and(|v| v.arg(1) != "none");
    let silent = !(told("capping") || told("filling") || sides.contains(&true));
    // Otherwise only what differs from the board is kept.
    let usual = board.unwrap_or_default().hole.unwrap_or_default();
    let same = hole == usual || silent && (inherits || told_none(s));
    let mut out = ViaFinish {
        front: cover("front"),
        back: cover("back"),
        hole: (!same).then_some(hole),
    };
    if board.is_none() {
        // The program's own default needs no words.
        let plain = |c: Option<Cover>| c.filter(|c| *c == Cover::Open);
        (out.front, out.back) = (plain(out.front), plain(out.back));
    }
    out
}
/// Does it say that the board decides about the hole?
fn told_none(s: &S) -> bool {
    ["capping", "filling"]
        .iter()
        .any(|k| s.get(k).is_some_and(|v| v.arg(1) == "none"))
}
fn copper(name: &str) -> Result<LayerId, String> {
    let layer = layer_id(name).filter(|l| l.0 <= B_CU.0);
    layer.ok_or_else(|| format!("{name:?} is not a copper layer"))
}

pub(crate) fn read(
    text: &str,
    vars: &BTreeMap<String, String>,
    log: &mut Log,
) -> Result<Read, String> {
    let root = sexp::parse(text)?;
    if root.head() != "kicad_pcb" {
        return Err("not a KiCad board".into());
    }
    let mut b = Board {
        layers: layers(&root, log),
        ..Board::default()
    };
    let known: BTreeSet<LayerId> = b.layers.iter().map(|l| l.id).collect();
    let nets = Nets(root.all("net").map(|n| (n.arg(1), n.arg(2))).collect());
    let mut links = Vec::new();
    let mut absent = Vec::new();
    let mut areas = Vec::new();
    let base = match root.get("setup") {
        Some(s) => footprint::margin(s, PadMargin::default())?,
        None => PadMargin::default(),
    };
    // Files before this version mean "not filled" when a via does not say it; found by trying.
    let version = root.get("version").and_then(|v| v.arg(1).parse().ok());
    let inherits = version.is_some_and(|v: u32| v >= 20_250_228);
    if let Some(s) = root.get("setup") {
        b.finish.vias = finish(s, None, inherits, log);
    }
    let usual = b.finish.vias;
    for item in root.items() {
        let head = item.head();
        let mut one = || -> Result<(), String> {
            match head {
                "footprint" | "module" => {
                    let (f, path) = placed(item, base, &nets, log)?;
                    let id = FootprintId::new();
                    links.push((id, path));
                    if attributes(item).any(|a| a == "dnp") {
                        absent.push(id);
                    }
                    b.footprints.insert(id, f);
                }
                "segment" | "arc" => {
                    let (a, end) = (item.pt_of("start")?, item.pt_of("end")?);
                    let seg = if head == "arc" {
                        let mid = item.pt_of("mid")?;
                        Seg::Arc { a, mid, b: end }
                    } else {
                        Seg::Line { a, b: end }
                    };
                    let named = item
                        .get("layer")
                        .or(item.get("layers"))
                        .map_or("", |l| l.arg(1));
                    let track = Track {
                        net: nets.of(item),
                        layer: copper(named)?,
                        width: item.width()?,
                        seg,
                        locked: locked(item),
                    };
                    let all = [
                        "start", "mid", "end", "width", "layer", "net", "uuid", "tstamp", "locked",
                        "status",
                    ];
                    log.rest("track", item, &all, "");
                    b.tracks.insert(TrackId::new(), track);
                }
                "via" => {
                    let span = item.need("layers")?;
                    let size = Nm::mm(item.need("size")?.num(1)?);
                    let drill = item.get("drill").map_or(Ok(0.0), |d| d.num(1))?;
                    let via = Via {
                        net: nets.of(item),
                        at: item.pt_of("at")?,
                        size,
                        drill: Nm::mm(drill),
                        from: copper(span.arg(1))?,
                        to: copper(span.arg(2))?,
                        locked: locked(item),
                        finish: finish(item, Some(usual), inherits, log),
                    };
                    let all = [
                        "at", "size", "drill", "layers", "net", "uuid", "tstamp", "locked", "free",
                        "status", "tenting", "covering", "plugging", "filling", "capping",
                    ];
                    log.rest("via", item, &all, "");
                    b.vias.insert(ViaId::new(), via);
                }
                "zone" => zone(item, &nets, &known, &mut b, &mut areas, log)?,
                "dimension" => dimension(item, &mut b)?,
                "table" => {
                    for cell in item.get("cells").map_or(&[][..], S::items) {
                        if cell.head() == "table_cell" {
                            text_box(cell, vars, &mut b)?;
                        }
                    }
                }
                "gr_text_box" => text_box(item, vars, &mut b)?,
                "target" => {
                    let (c, size) = (item.pt_of("at")?, item.need("size")?.num(1)?);
                    let r = Nm::mm(size).0 / 2;
                    let layer = item.need("layer")?.arg(1);
                    let cross = [(Pt::new(r, 0)), Pt::new(0, r)];
                    let pen = item.width()?;
                    for d in cross {
                        line(&mut b, layer, pen, c - d, c + d);
                    }
                }
                h if h.starts_with("gr_") => {
                    let words = (h == "gr_text").then(|| expand(item.arg(1), vars));
                    let found = footprint::drawings(item, words.as_deref(), Angle(0))?;
                    if found.is_empty() && !hidden(item) {
                        let at = item.get("layer").map_or("", |l| l.arg(1));
                        log.note(&format!("{h} left out"), at);
                    }
                    if item.get("net").is_some() {
                        log.note("copper drawing loses its net", "");
                    }
                    for d in found {
                        draw(&mut b, d);
                    }
                }
                "setup" => {
                    let key = "solder_mask_min_width";
                    if item.get(key).is_some_and(|v| v.num(1) != Ok(0.0)) {
                        log.note(&format!("board setting ({key}) is not imported"), "");
                    }
                }
                "group" => log.note("groups are not kept, their items are", ""),
                "generated" => log.note("tuned tracks are plain tracks now", ""),
                "image" => log.note("pictures on the board are not imported", ""),
                "embedded_files" => log.note("embedded files are not imported", ""),
                "" | "kicad_pcb" | "version" | "generator" | "generator_version" | "host"
                | "general" | "paper" | "page" | "title_block" | "layers" | "net" | "property"
                | "embedded_fonts" => {}
                other => log.note(&format!("({other}) on the board is not imported"), ""),
            }
            Ok(())
        };
        if let Err(e) = one() {
            log.note(&format!("({head}) on the board left out: {e}"), item.arg(1));
        }
    }
    Ok(Read {
        board: b,
        links,
        absent,
        info: crate::sch::info(&root, vars, log),
        areas,
    })
}
fn draw(b: &mut Board, mut d: Drawing) {
    if d.layer != EDGE || matches!(d.kind, DrawingKind::Text { .. }) {
        b.drawings.insert(ShapeId::new(), d);
        return;
    }
    // A filled shape on the edge means its contour.
    if let DrawingKind::Poly(p) = &mut d.kind {
        for kind in crate::ring(std::mem::take(&mut p.outer), false) {
            b.outline.push(Drawing { kind, ..d.clone() });
        }
    } else {
        b.outline.push(d);
    }
}
fn line(b: &mut Board, layer: &str, width: Nm, from: Pt, to: Pt) {
    for layer in layer_ids(layer) {
        let kind = DrawingKind::Seg(Seg::Line { a: from, b: to });
        draw(b, Drawing { layer, width, kind });
    }
}
fn kind(l: LayerId) -> LayerKind {
    match l.0 {
        0..=31 => LayerKind::Copper,
        34 | 35 => LayerKind::Paste,
        36 | 37 => LayerKind::Silk,
        38 | 39 => LayerKind::Mask,
        44 => LayerKind::Edge,
        46 | 47 => LayerKind::Courtyard,
        48 | 49 => LayerKind::Fab,
        _ => LayerKind::User,
    }
}
/// The stackup from top to bottom, then the layers that are not part of it.
fn layers(root: &S, log: &mut Log) -> Vec<Layer> {
    let mut all: Vec<(LayerId, String)> = Vec::new();
    for l in root.get("layers").map_or(&[][..], S::items).iter().skip(1) {
        let name = l.arg(1);
        match layer_id(name) {
            Some(id) => {
                let shown = Some(l.arg(3)).filter(|n| !n.is_empty()).unwrap_or(name);
                all.push((id, shown.into()));
            }
            // The adhesive and rescue layers are always there and mostly empty; items on them are reported one by one.
            None => log.note("layer is not available, items on it are left out", name),
        }
    }
    for (id, name) in [(F_CU, "F.Cu"), (B_CU, "B.Cu"), (EDGE, "Edge.Cuts")] {
        if !all.iter().any(|l| l.0 == id) {
            all.push((id, name.into()));
        }
    }
    all.sort_by_key(|l| (l.0.0 > B_CU.0, l.0));
    let mut out: Vec<Layer> = Vec::new();
    let stack = root.get("setup").and_then(|s| s.get("stackup"));
    let mut dielectric = 100;
    for s in stack
        .map_or(&[][..], S::items)
        .iter()
        .filter(|s| s.head() == "layer")
    {
        let number = |k: &str| s.get(k).and_then(|v| v.num(1).ok());
        let id = layer_id(s.arg(1));
        if s.items().iter().any(|i| i.text() == "addsublayer") {
            log.note(
                "dielectric made of several sheets keeps only the first",
                s.arg(1),
            );
        }
        let (id, name, kind) = match id {
            Some(id) => {
                let shown = all.iter().find(|l| l.0 == id).map(|l| l.1.clone());
                (id, shown.unwrap_or_else(|| s.arg(1).into()), kind(id))
            }
            None => {
                dielectric += 1;
                let name = s.get("material").map_or(s.arg(1), |m| m.arg(1));
                (LayerId(dielectric - 1), name.into(), LayerKind::Dielectric)
            }
        };
        out.push(Layer {
            id,
            name,
            kind,
            thickness: Nm::mm(number("thickness").unwrap_or(0.0)),
            epsilon_r: number("epsilon_r"),
        });
    }
    let copper: Vec<_> = all.iter().filter(|l| l.0.0 <= B_CU.0).cloned().collect();
    if !copper.iter().all(|c| out.iter().any(|l| l.id == c.0)) {
        // No stackup: the usual copper, and the rest of the thickness in equal parts between.
        const CU: i64 = 35_000;
        let general = root.get("general").and_then(|g| g.get("thickness"));
        let total = Nm::mm(general.and_then(|t| t.num(1).ok()).unwrap_or(1.6)).0;
        let gaps = copper.len() as i64 - 1;
        let gap = ((total - CU * copper.len() as i64) / gaps.max(1)).max(0);
        out.clear();
        for (i, (id, name)) in copper.into_iter().enumerate() {
            if i > 0 {
                out.push(Layer {
                    id: LayerId(99 + i as u16),
                    name: "FR4".into(),
                    kind: LayerKind::Dielectric,
                    thickness: Nm(gap),
                    epsilon_r: Some(4.5),
                });
            }
            out.push(Layer {
                id,
                name,
                kind: LayerKind::Copper,
                thickness: Nm(CU),
                epsilon_r: None,
            });
        }
    }
    for (id, name) in all {
        if !out.iter().any(|l| l.id == id) {
            out.push(Layer {
                id,
                name,
                kind: kind(id),
                thickness: Nm(if kind(id) == LayerKind::Mask {
                    10_000
                } else {
                    0
                }),
                epsilon_r: None,
            });
        }
    }
    out
}

fn attributes<'a>(s: &'a S<'a>) -> impl Iterator<Item = &'a str> {
    let all = s.get("attr").map_or(&[][..], S::items);
    all.iter().skip(1).map(S::text)
}

/// A footprint and the path of its symbol. The model shows the back as KiCad's library view turned over left to right,
/// the file as turned over top to bottom; half a turn is the difference, so the footprint stays that of the library.
fn placed(s: &S, base: PadMargin, nets: &Nets, log: &mut Log) -> Result<(Placed, String), String> {
    let at = s.need("at")?;
    let turn = angle(at)?;
    let back = s.get("layer").is_some_and(|l| l.arg(1) == "B.Cu");
    let mut f = footprint::read(s, turn, base)?;
    let (mut designator, mut value) = ("", "");
    for p in s.all("property") {
        match p.arg(1) {
            "Reference" => designator = p.arg(2),
            "Value" => value = p.arg(2),
            "Footprint" | "Datasheet" | "Description" => {}
            name if p.get("layer").is_some() && !hidden(p) && !p.arg(2).is_empty() => {
                log.note("field shown on the board is not drawn", name);
            }
            _ => {}
        }
    }
    let old = s.all("fp_text").find(|t| t.arg(1) == "reference");
    if let Some(t) = old.filter(|_| designator.is_empty()) {
        designator = t.arg(2);
    }
    let old = s.all("fp_text").find(|t| t.arg(1) == "value");
    if let Some(t) = old.filter(|_| value.is_empty()) {
        value = t.arg(2);
    }
    // A board without values repeats the name of the footprint, or its last part, in their place.
    if f.name.rsplit(':').next() == value.rsplit(':').next() {
        value = "";
    }
    if back {
        let half = |a: i32| Angle(a.rem_euclid(360_000));
        for d in &mut f.drawings {
            map_pts(&mut d.kind, |p| Pt::new(p.x.0, -p.y.0));
            if let DrawingKind::Text { rot, .. } = &mut d.kind {
                *rot = half(180_000 - rot.0);
            }
            d.layer = flip(d.layer);
        }
        for p in &mut f.pads {
            p.at = Pt::new(p.at.x.0, -p.at.y.0);
            p.rot = half(-p.rot.0);
            if let PadShape::Polygon(ring) = &mut p.shape {
                ring.iter_mut().for_each(|q| *q = Pt::new(q.x.0, -q.y.0));
            }
            p.layers.iter_mut().for_each(|l| *l = flip(*l));
        }
    }
    for p in &mut f.pads {
        p.rot = Angle(p.rot.0.rem_euclid(360_000));
        p.layers.sort();
        if p.drill
            .as_ref()
            .is_some_and(|d| d.size.x.0 <= 0 || d.size.y.0 <= 0)
        {
            p.drill = None;
        }
    }
    let before = f.pads.len();
    f.pads.retain(|p| p.size.x.0 > 0 && p.size.y.0 > 0);
    if f.pads.len() < before {
        log.note("pad without a size left out", designator);
    }
    // One net for each pad number in the model; a number with several nets is split.
    let mut found: BTreeMap<String, NetName> = BTreeMap::new();
    for pad in s.all("pad") {
        let Some(net) = nets.of(pad) else { continue };
        match found.get(pad.arg(1)) {
            None => {
                found.insert(pad.arg(1).into(), net);
            }
            Some(n) if *n == net => {}
            Some(_) => {
                let number = (2..).map(|k| format!("{}_{k}", pad.arg(1)));
                let number = number
                    .into_iter()
                    .find(|n| found.get(n).is_none_or(|o| *o == net));
                let at = pad.pt_of("at")?;
                let at = if back { Pt::new(at.x.0, -at.y.0) } else { at };
                if let Some(number) = number
                    && let Some(p) = f
                        .pads
                        .iter_mut()
                        .find(|p| p.number == pad.arg(1) && p.at == at)
                {
                    p.number.clone_from(&number);
                    found.insert(number, net);
                }
                log.note(
                    "pads with one number but different nets got numbers of their own",
                    designator,
                );
            }
        }
    }
    let dnp = attributes(s).any(|a| a == "dnp");
    let nothing = found.is_empty() && f.pads.iter().all(|p| p.drill.is_some());
    for a in attributes(s) {
        // What is not fitted is not placed, and holes are in no list.
        let kept = match a {
            "smd" | "through_hole" | "board_only" | "dnp" => true,
            "exclude_from_pos_files" => dnp || nothing,
            "exclude_from_bom" => nothing,
            _ => false,
        };
        if !kept {
            log.note(&format!("footprint attribute {a} is not kept"), designator);
        }
    }
    const PAD: &[&str] = &[
        "at",
        "size",
        "drill",
        "layers",
        "net",
        "uuid",
        "tstamp",
        "roundrect_rratio",
        "chamfer_ratio",
        "chamfer",
        "rect_delta",
        "options",
        "primitives",
        "pinfunction",
        "pintype",
        "locked",
        "remove_unused_layers",
        "keep_end_layers",
        "property",
        "solder_mask_margin",
        "solder_paste_margin",
        "solder_paste_margin_ratio",
    ];
    for pad in s.all("pad") {
        log.rest("pad", pad, PAD, designator);
        if pad
            .get("remove_unused_layers")
            .is_some_and(|r| r.arg(1) != "no")
        {
            log.note(
                "pad without rings on unused layers gets them everywhere",
                designator,
            );
        }
    }
    const KNOWN: &[&str] = &[
        "layer",
        "uuid",
        "tstamp",
        "tedit",
        "at",
        "descr",
        "tags",
        "property",
        "path",
        "sheetname",
        "sheetfile",
        "attr",
        "fp_text",
        "fp_line",
        "fp_rect",
        "fp_circle",
        "fp_arc",
        "fp_poly",
        "fp_curve",
        "pad",
        "model",
        "locked",
        "embedded_fonts",
        "units",
        "duplicate_pad_numbers_are_jumpers",
        "solder_mask_margin",
        "solder_paste_margin",
        "solder_paste_margin_ratio",
        "solder_paste_ratio",
        "version",
        "generator",
        "generator_version",
    ];
    log.rest("footprint", s, KNOWN, designator);
    for g in s.items().iter().filter(|g| g.head().starts_with("fp_")) {
        let named = g.get("layer").or(g.get("layers"));
        if named.is_some_and(|l| layer_ids(l.arg(1)).is_empty()) {
            log.note(
                "drawing of a footprint on a layer that is not available",
                designator,
            );
        }
    }
    let path = s.get("path").map_or("", |p| p.arg(1)).to_string();
    let extra = if back { 180_000 } else { 0 };
    let placed = Placed {
        symbol: None,
        designator: designator.into(),
        footprint: f,
        at: at.pt()?,
        rot: Angle((turn.0 + extra).rem_euclid(360_000)),
        back,
        locked: locked(s),
        nets: found,
        not_fitted: false,
        value: value.into(),
    };
    Ok((placed, path))
}

fn zone(
    s: &S,
    nets: &Nets,
    known: &BTreeSet<LayerId>,
    b: &mut Board,
    areas: &mut Vec<Named>,
    log: &mut Log,
) -> Result<(), String> {
    let net = match s.get("net_name").map(|n| n.arg(1)) {
        Some(n) if !n.is_empty() => Some(NetName(clean(n))),
        _ => nets.of(s),
    };
    let whom = net.as_ref().map_or("", |n| n.0.as_str()).to_string();
    let named = s.get("layers").or(s.get("layer")).map_or(&[][..], S::items);
    let mut layers: Vec<LayerId> = Vec::new();
    for l in named.iter().skip(1) {
        // Here "*.Cu" means the inner layers too.
        match l.text() {
            "*.Cu" => layers.extend(known.iter().filter(|l| l.0 <= B_CU.0)),
            "F&B.Cu" => layers.extend([F_CU, B_CU]),
            n => layers.extend(layer_ids(n)),
        }
    }
    layers.sort();
    layers.dedup();
    let mut rings = s.all("polygon").map(points);
    let outer = rings.next().ok_or("it has no outline")??;
    let holes = rings.collect::<Result<Vec<_>, _>>()?;
    let outline = if holes.is_empty() {
        outer
    } else {
        bridged(&Poly { outer, holes })?
    };
    if outline.len() < 3 {
        return Err("its outline is not an area".into());
    }
    if !layers.iter().any(|l| l.0 <= B_CU.0) {
        log.note(
            "area on a layer without copper is drawn as a filled shape",
            &whom,
        );
        for layer in layers {
            let kind = DrawingKind::Poly(Poly {
                outer: outline.clone(),
                holes: vec![],
            });
            draw(
                b,
                Drawing {
                    layer,
                    width: Nm(0),
                    kind,
                },
            );
        }
        return Ok(());
    }
    layers.retain(|l| l.0 <= B_CU.0);
    let keepout = s.get("keepout");
    let name = s.get("name").map_or("", |n| n.arg(1));
    let mut free = false;
    if let Some(k) = keepout {
        let items = ["tracks", "vias", "pads", "copperpour"];
        let no = |n: &&str| k.get(n).is_some_and(|v| v.arg(1) == "not_allowed");
        let count = items.iter().filter(|n| no(n)).count();
        free = count == 0;
        if free && name.is_empty() {
            unused_area(b, outline, log);
            return Ok(());
        }
        if count > 0 && count < items.len() {
            let free: Vec<_> = items.iter().filter(|n| !no(n)).copied().collect();
            log.note(&format!("keepout now also bans {}", free.join(", ")), &whom);
        }
        if k.get("footprints")
            .is_some_and(|v| v.arg(1) == "not_allowed")
        {
            log.note("keepout no longer bans footprints", &whom);
        }
    }
    if !name.is_empty() {
        areas.push(Named {
            name: name.into(),
            ring: outline.clone(),
            free,
            partly: known.iter().any(|l| l.0 <= B_CU.0 && !layers.contains(l)),
        });
    }
    if free {
        return Ok(());
    }
    let teardrop = s.get("attr").is_some_and(|a| a.get("teardrop").is_some());
    let priority: u32 = s
        .get("priority")
        .and_then(|p| p.arg(1).parse().ok())
        .unwrap_or(0);
    let priority = if teardrop {
        TEARDROP
    } else {
        priority.min(TEARDROP - 1)
    };
    let mut fill: BTreeMap<LayerId, Vec<Poly>> = BTreeMap::new();
    if keepout.is_none() {
        for f in s.all("filled_polygon") {
            let layer = f.get("layer").map_or("", |l| l.arg(1));
            let layer = layer_id(layer).or(layers.first().copied());
            let outer = points(f)?;
            if let Some(l) = layer.filter(|_| outer.len() > 2) {
                fill.entry(l).or_default().push(Poly {
                    outer,
                    holes: vec![],
                });
            }
        }
        if !teardrop {
            log.note("clearance, thermal and corner settings of pours are not kept, the design rules apply", &whom);
        }
        if s.get("fill")
            .is_some_and(|f| f.get("mode").is_some_and(|m| m.arg(1) == "hatch"))
        {
            log.note("hatched pour becomes solid when it is filled again", &whom);
        }
    }
    let filled_at = (!fill.is_empty()).then_some(0);
    let zone = Zone {
        net: net.filter(|_| keepout.is_none()),
        layers,
        outline,
        priority,
        keepout: keepout.is_some(),
        fill,
        filled_at,
    };
    b.zones.insert(ZoneId::new(), zone);
    Ok(())
}
/// A rule area that no rule uses.
pub(crate) fn unused_area(b: &mut Board, ring: Vec<Pt>, log: &mut Log) {
    let what = "rule area without a copper ban is drawn as lines only";
    log.note(what, "");
    for kind in crate::ring(ring, false) {
        let (layer, width) = (LayerId(40), Nm(100_000));
        draw(b, Drawing { layer, width, kind });
    }
}
fn text_box(s: &S, vars: &BTreeMap<String, String>, b: &mut Board) -> Result<(), String> {
    let ring = match s.get("pts") {
        Some(_) => points(s)?,
        None => crate::corners(s.pt_of("start")?, s.pt_of("end")?),
    };
    let count = ring.len().max(1) as i64;
    let sum = |f: fn(&Pt) -> i64| ring.iter().map(f).sum::<i64>() / count;
    let middle = Pt::new(sum(|p| p.x.0), sum(|p| p.y.0));
    let words = expand(s.arg(1), vars);
    let font = s
        .get("effects")
        .and_then(|e| e.get("font"))
        .and_then(|f| f.get("size"));
    let height = Nm::mm(font.map_or(Ok(1.0), |f| f.num(1))?);
    let rot = s.get("angle").map_or(Ok(0.0), |a| a.num(1))?;
    let width = s.width()?;
    for layer in s.get("layer").map_or(vec![], |l| layer_ids(l.arg(1))) {
        if s.get("border").is_none_or(|v| v.arg(1) != "no") {
            for kind in crate::ring(ring.clone(), false) {
                draw(b, Drawing { layer, width, kind });
            }
        }
        let kind = DrawingKind::Text {
            at: middle,
            text: words.clone(),
            height,
            rot: Angle((rot * 1000.0) as i32),
        };
        if !words.trim().is_empty() {
            draw(b, Drawing { layer, width, kind });
        }
    }
    Ok(())
}

/// The lines and the text of a dimension.
fn dimension(s: &S, b: &mut Board) -> Result<(), String> {
    let layer = s.need("layer")?.arg(1).to_string();
    let p = points(s)?;
    let (Some(&a), Some(&z)) = (p.first(), p.last()) else {
        return Err("it has no points".into());
    };
    let style = s.get("style");
    let size = |k: &str, default: f64| -> Result<f64, String> {
        let v = style
            .and_then(|t| t.get(k))
            .map_or(Ok(default), |v| v.num(1));
        v.map(|v| v * 1e6)
    };
    let pen = Nm(size("thickness", 0.1)? as i64);
    let (offset, beyond, head) = (
        size("extension_offset", 0.5)?,
        size("extension_height", 0.6)?,
        size("arrow_length", 1.27)?,
    );
    let height = s.get("height").map_or(Ok(0.0), |h| h.num(1))? * 1e6;
    let v = |p: Pt| (p.x.0 as f64, p.y.0 as f64);
    let step = |p: Pt, d: (f64, f64), l: f64| {
        Pt::new(
            p.x.0 + (d.0 * l).round() as i64,
            p.y.0 + (d.1 * l).round() as i64,
        )
    };
    let unit = |from: Pt, to: Pt| {
        let (f, t) = (v(from), v(to));
        let l = cc_geom::dist(from, to).max(1.0);
        ((t.0 - f.0) / l, (t.1 - f.1) / l)
    };
    let mut lines: Vec<(Pt, Pt)> = Vec::new();
    let mut arrow = |tip: Pt, d: (f64, f64)| {
        for t in [27.5_f64, -27.5] {
            let (sin, cos) = t.to_radians().sin_cos();
            let side = (d.0 * cos - d.1 * sin, d.0 * sin + d.1 * cos);
            lines.push((tip, step(tip, side, head)));
        }
    };
    match s.get("type").map_or("aligned", |t| t.arg(1)) {
        "center" => {
            let d = z - a;
            let turned = Pt::new(d.y.0, -d.x.0);
            lines = vec![(a - d, a + d), (a - turned, a + turned)];
        }
        "leader" | "radial" => {
            arrow(a, unit(a, z));
            lines.push((a, z));
            let text = s
                .get("gr_text")
                .and_then(|t| Some((t, t.pt_of("at").ok()?)));
            if let Some((t, at)) = text.filter(|_| s.get("leader_length").is_none()) {
                // Up to the text, which counts as a box.
                let font = t
                    .get("effects")
                    .and_then(|e| e.get("font")?.get("size")?.num(1).ok());
                let tall = font.unwrap_or(1.0) * 1e6;
                let half = (tall * 0.4 * (t.arg(1).chars().count() as f64 + 1.0), tall);
                let (dx, dy) = ((at.x.0 - z.x.0) as f64, (at.y.0 - z.y.0) as f64);
                let inside = (half.0 / dx.abs()).min(half.1 / dy.abs());
                if inside < 1.0 {
                    lines.push((z, step(z, (dx, dy), 1.0 - inside)));
                }
            } else if let Some((_, t)) = text {
                let room = s.get("leader_length").map_or(Ok(2.0), |l| l.num(1))? * 1e6;
                let side = if t.x < z.x { -1.0 } else { 1.0 };
                lines.push((z, step(z, (side, 0.0), room.max(0.0))));
            }
        }
        kind => {
            // Where the two feet meet the measuring line.
            let upright =
                kind == "orthogonal" && s.get("orientation").is_some_and(|o| o.arg(1) == "1");
            let out = match (kind, upright) {
                ("orthogonal", false) => (0.0, 1.0),
                ("orthogonal", true) => (1.0, 0.0),
                _ => {
                    let d = unit(a, z);
                    (-d.1, d.0)
                }
            };
            let from = step(a, out, height);
            let to = match (kind, upright) {
                ("orthogonal", false) => Pt { x: z.x, y: from.y },
                ("orthogonal", true) => Pt { x: from.x, y: z.y },
                _ => step(z, out, height),
            };
            arrow(from, unit(from, to));
            arrow(to, unit(to, from));
            lines.push((from, to));
            for (foot, end) in [(a, from), (z, to)] {
                let d = unit(foot, end);
                lines.push((step(foot, d, offset), step(end, d, beyond)));
            }
        }
    }
    for (p, q) in lines {
        line(b, &layer, pen, p, q);
    }
    if let Some(t) = s.get("gr_text") {
        for d in footprint::drawings(t, Some(t.arg(1)), Angle(0))? {
            draw(b, d);
        }
    }
    Ok(())
}
