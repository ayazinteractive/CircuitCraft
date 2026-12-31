//! Placement: parts that move with their tracks, new parts sorted beside the board, and a first automatic placement.
mod arrays;
mod auto;
mod carry;
mod copper;
mod dims;
mod groups;
mod thermal;
mod tidy;
use crate::edit_ops::shift;
use crate::run::{Res, bad, board, board_mut, params, parse};
use crate::table::schema;
use crate::{Access, CommandSpec, Effect};
use cc_drc::{Copper, Drc};
use cc_geom::{in_ring, place};
use cc_model::*;
pub use dims::redraw;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;
pub use thermal::exposed_pads;

/// What a reply says when zones have to be poured again.
pub const STALE: &str = "The copper of the zones is out of date, so connections through them do not count. Run pour.fill when the edits are done, before checking or exporting";
pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "board.shift",
        label: "Move or turn parts",
        icon: "select",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"Moves board items as one group and then turns its parts around the middle of the group. Tracks and vias on the pads follow, at 45 and 90 degrees; tracks: false leaves them where they are. The reply names pads that lost a track (left_behind), nets that lost a connection (opened), clearance faults of the moved copper (clashes) and parts whose courtyards overlap (overlaps)","properties":{"items":"#,
            schema!(items),
            r#","by":"#,
            schema!(pt),
            r#","quarter_turns":{"type":"integer","minimum":0,"maximum":3,"description":"Counterclockwise"},"angle":{"type":"integer","description":"Further turn in thousandths of a degree, counterclockwise"},"tracks":{"type":"boolean","default":true}},"required":["items"],"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "board.arrange",
        label: "Arrange beside the board",
        icon: "arrange",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"Puts parts beside the board in groups that follow the schematic, small parts next to the IC they belong to. Without items: every part outside the board outline. Locked parts and parts with tracks stay","properties":{"items":"#,
            schema!(items),
            r#"},"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "board.place",
        label: "Place automatically",
        icon: "auto_place",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"A starting point, not a finished layout: places parts inside the outline with short connections and no overlaps, connectors at an edge. It knows nothing about heat, noise or mechanics. Without items: every part that is not locked and has no tracks. Parts keep their side","properties":{"items":"#,
            schema!(items),
            r#","seed":{"type":"integer","minimum":0}},"additionalProperties":false}"#
        ),
    },
];
macro_rules! point {
    () => { r#"{"type":"object","properties":{"x":{"type":"integer"},"y":{"type":"integer"}},"required":["x","y"],"additionalProperties":false}"# };
}
pub const MORE: &[CommandSpec] = &[
    CommandSpec {
        id: "board.array",
        label: "Array of parts, vias or holes",
        icon: "grid",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"Give either grid or circle. Without copies the items must be parts: the first one stays and the others take the next places in the given order, row by row or counterclockwise, tracks following. With copies the items stay and every other place gets a copy of them; parts of the schematic cannot be copied. The reply lists clashes and overlaps","properties":{"items":"#,
            schema!(items),
            r#","grid":{"type":"object","properties":{"columns":{"type":"integer","minimum":1},"rows":{"type":"integer","minimum":1,"description":"Only with copies"},"step":"#,
            point!(),
            r#"},"required":["columns","step"],"additionalProperties":false},"circle":{"type":"object","properties":{"center":"#,
            point!(),
            r#","count":{"type":"integer","minimum":2,"description":"Places on the circle, with the first; only with copies"},"angle":{"type":"integer","description":"From the first to the last place in thousandths of a degree, counterclockwise; default: the whole circle, evenly"},"turn":{"type":"boolean","default":true,"description":"Parts turn with the circle"}},"required":["center"],"additionalProperties":false},"copies":{"type":"boolean","default":false}},"required":["items"],"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "board.swap",
        label: "Swap two parts",
        icon: "swap",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"Two parts change places: position, angle and side. Tracks follow their part; tracks: false leaves them. The reply is that of board.shift","properties":{"items":"#,
            schema!(items),
            r#","tracks":{"type":"boolean","default":true}},"required":["items"],"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "board.snap",
        label: "Align parts to grid",
        icon: "grid",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"Moves the origin of each part to the nearest grid point; tracks follow","properties":{"items":"#,
            schema!(items),
            r#","grid":{"type":"integer","minimum":1,"description":"nm"}},"required":["items","grid"],"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "board.dimension",
        label: "Dimension",
        icon: "distribute_x",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"A dimension with its figure in mm. An end at the center of a pad, hole or via, at the origin of a part or at a corner of the board sticks to it and follows; any other end is a fixed place, and the reply says which. If what it measures goes away, the dimension goes too; so it does when one of its lines is deleted","properties":{"kind":{"enum":["aligned","horizontal","vertical","radius","hole"]},"from":"#,
            point!(),
            r#","to":"#,
            point!(),
            r#","at":"#,
            point!(),
            r#","layer":{"type":"integer","minimum":0,"maximum":65535,"description":"Default: the first user layer, which is added if there is none"},"height":{"type":"integer","minimum":100000,"maximum":50000000,"description":"Of the figure; default 1 mm"}},"required":["kind","from","at"],"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "route.set",
        label: "Change tracks and vias",
        icon: "track",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"Changes tracks and vias in place; what is left out stays. width and layer are for tracks, size, drill, from, to and finish for vias: other layers than the outer two make a blind or buried via, which costs more. The reply lists clashes, and in opened the nets that lost a connection","properties":{"items":"#,
            schema!(items),
            r#","net":{"type":"string"},"width":{"type":"integer","minimum":1},"layer":{"type":"integer","minimum":0,"maximum":31},"size":{"type":"integer","minimum":1},"drill":{"type":"integer","minimum":1},"from":{"type":"integer","minimum":0,"maximum":31},"to":{"type":"integer","minimum":0,"maximum":31},"finish":"#,
            crate::finish::finish_schema!(),
            r#"},"required":["items"],"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "route.connected",
        label: "Find connected copper",
        icon: "track",
        shortcut: None,
        effect: Effect::Read,
        input: concat!(
            r#"{"type":"object","description":"The tracks and vias that are joined to the given ones by touching, with them: the whole connection from pad to pad with its branches. Zones do not count","properties":{"items":"#,
            schema!(items),
            r#","through_pads":{"type":"boolean","default":false,"description":"Go on beyond the pads"}},"required":["items"],"additionalProperties":false}"#
        ),
    },
    CommandSpec {
        id: "pour.thermal",
        label: "Thermal vias",
        icon: "stitch",
        shortcut: None,
        effect: Effect::Edit,
        input: concat!(
            r#"{"type":"object","description":"Vias in the exposed pad of a QFN, DFN or power part, on the pad's net and from the top to the bottom copper. A second run replaces the unlocked vias of the first. Places too close to other copper or holes are left out. Run pour.fill afterwards","properties":{"id":{"type":"string","description":"Footprint id or designator"},"pad":{"type":"string","description":"Pad number; default: the largest pad without a hole"},"count":{"type":"integer","minimum":1,"description":"Default: as many as fit at this pitch, at most 6 by 6"},"pitch":{"type":"integer","minimum":1,"description":"Default 1.2 mm, or what the via size needs"},"drill":{"type":"integer","minimum":1,"description":"Default: from the rules of the net"},"size":{"type":"integer","minimum":1},"finish":"#,
            crate::finish::finish_schema!(),
            r#"},"required":["id"],"additionalProperties":false}"#
        ),
    },
];
params! {
    ShiftP { items: Vec<Item>, by: Option<Pt>, quarter_turns: Option<u8>, angle: Option<Angle>, tracks: Option<bool> }
    ArrangeP { items: Option<Vec<Item>> }
    PlaceP { items: Option<Vec<Item>>, #[serde(default)] seed: u64 }
}
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "board.shift" => parse(v).and_then(|q| shift_parts(next, q)),
        "board.arrange" => parse::<ArrangeP>(v).and_then(|q| {
            let (ids, stay) = chosen(next, q.items, true)?;
            groups::arrange(board_groups(next), board_mut(next)?, &ids);
            Ok(json!({"arranged": ids.len(), "skipped": stay}))
        }),
        "board.place" => parse::<PlaceP>(v).and_then(|q| {
            let (ids, stay) = chosen(next, q.items, false)?;
            let mut out = auto::place_parts(next, &ids, q.seed, &access.cancel)?;
            out["skipped"] = json!(stay);
            Ok(out)
        }),
        "board.dimension" => parse(v).and_then(|q| dims::add(next, q)),
        "board.swap" | "board.snap" | "board.array" => arrays::run(id, v, next),
        "route.set" => parse(v).and_then(|q| copper::set(next, q)),
        "route.connected" => parse(v).and_then(|q| copper::connected(next, &q)),
        "pour.thermal" => parse(v).and_then(|q| thermal::vias(next, q)),
        _ => return None,
    })
}
/// What the board needs after another module's command: tracks follow the parts that moved, and new parts are sorted.
pub fn follow(id: &str, old: &Arc<Project>, next: &mut Arc<Project>, out: &mut Value) -> Res<()> {
    match id {
        "edit.move" | "edit.align" | "board.move" | "board.rotate" | "board.flip" => {
            let left = bring(old, next)?;
            if !left.is_empty() {
                out["left_behind"] = json!(left);
            }
            let open = opened(old, next);
            if !open.is_empty() {
                out["opened"] = json!(open);
            }
        }
        "board.update_from_schematic" => {
            let was = old.board.as_ref();
            let ids: Vec<FootprintId> = (board(next)?.footprints.keys())
                .filter(|id| was.is_none_or(|b| !b.footprints.contains_key(id)))
                .copied()
                .collect();
            if !ids.is_empty() {
                groups::arrange(board_groups(next), board_mut(next)?, &ids);
            }
        }
        _ => {}
    }
    Ok(())
}
/// The parts outside the board edge that can be placed, in the order of the schematic.
pub fn unplaced(p: &Project) -> Vec<FootprintId> {
    let Some(b) = &p.board else { return Vec::new() };
    let edge = edges(b);
    let out = |id: &FootprintId| {
        let f = b.footprints.get(id);
        f.is_some_and(|f| !f.locked && !inside(&edge, middle(f)))
    };
    // Sorting them by the schematic costs more than looking for them.
    if edge.is_empty() || !b.footprints.keys().any(out) {
        return Vec::new();
    }
    board_groups(p).into_iter().flatten().filter(out).collect()
}
/// The design rule error that the tracks and vias of `new` have more than those of `old`, if there is one. Only what
/// differs between the two is looked at; poured copper is not, since it gives way.
pub fn added_fault(old: &Project, new: &Project) -> Option<Finding> {
    let (a, b) = (old.board.as_ref()?, new.board.as_ref()?);
    let changed = |x: &Board, y: &Board| -> Vec<Item> {
        let tracks = x.tracks.iter().filter(|(i, t)| y.tracks.get(i) != Some(t));
        let vias = x.vias.iter().filter(|(i, v)| y.vias.get(i) != Some(v));
        let tracks = tracks.map(|(i, _)| Item::Track(*i));
        tracks.chain(vias.map(|(i, _)| Item::Via(*i))).collect()
    };
    let faults = |p: &Project, items: Vec<Item>| -> Vec<Finding> {
        if items.is_empty() {
            return Vec::new();
        }
        let drc = Drc::new(p);
        let all = items.iter().flat_map(|i| drc.faults(i));
        all.filter(|f| f.severity == Severity::Error).collect()
    };
    let now = faults(new, changed(b, a));
    if now.is_empty() {
        return None;
    }
    let mut was = faults(old, changed(a, b));
    now.into_iter().find(|f| {
        // Each old one makes up for one like it with the same thing.
        let other = |x: &Finding| x.subjects.last().cloned();
        let like = |x: &Finding| (&x.code, other(x)) == (&f.code, other(f));
        match was.iter().position(like) {
            Some(i) => {
                was.swap_remove(i);
                false
            }
            None => true,
        }
    })
}
/// The limits that hold where no rule and no net class sets one.
pub fn default_limits() -> Limits {
    Drc::new(&Project::default()).limits_for(None, F_CU, Pt::default())
}
fn board_groups(p: &Project) -> Vec<Vec<FootprintId>> {
    groups::groups(p).into_iter().map(|g| g.parts).collect()
}
/// Nets that have more open connections than before. The net under everything above: it should never find one.
fn opened(old: &Project, new: &Project) -> Vec<NetName> {
    let (Some(a), Some(b)) = (&old.board, &new.board) else {
        return Vec::new();
    };
    let mut nets: BTreeSet<&NetName> = BTreeSet::new();
    for (x, y) in [(a, b), (b, a)] {
        let tracks = x.tracks.iter().filter(|(i, t)| y.tracks.get(i) != Some(t));
        nets.extend(tracks.filter_map(|(_, t)| t.net.as_ref()));
        let vias = x.vias.iter().filter(|(i, v)| y.vias.get(i) != Some(v));
        nets.extend(vias.filter_map(|(_, v)| v.net.as_ref()));
    }
    let moved = |id: &FootprintId, f: &Placed| {
        let g = b.footprints.get(id);
        g.is_some_and(|g| (f.at, f.rot, f.back) != (g.at, g.rot, g.back))
    };
    let parts = a.footprints.iter().filter(|(i, f)| moved(i, f));
    nets.extend(parts.flat_map(|(_, f)| f.nets.values()));
    // Copper areas are poured again after a move, so they count neither before nor after.
    let open = |b: &Board| {
        let own = |n: &Option<NetName>| n.as_ref().is_some_and(|n| nets.contains(n));
        let some = Board {
            tracks: (b.tracks.iter().filter(|t| own(&t.1.net)))
                .map(|(i, t)| (*i, t.clone()))
                .collect(),
            vias: (b.vias.iter().filter(|v| own(&v.1.net)))
                .map(|(i, v)| (*i, v.clone()))
                .collect(),
            footprints: (b.footprints.iter())
                .filter(|(_, f)| f.nets.values().any(|n| nets.contains(n)))
                .map(|(i, f)| (*i, f.clone()))
                .collect(),
            ..Default::default()
        };
        let mut count: std::collections::BTreeMap<NetName, usize> = Default::default();
        for (n, ..) in cc_net::ratsnest(&some) {
            *count.entry(n).or_default() += 1;
        }
        count
    };
    let was = open(a);
    let now = open(b).into_iter();
    now.filter(|(n, k)| nets.contains(n) && *k > was.get(n).copied().unwrap_or(0))
        .map(|x| x.0)
        .collect()
}
/// Tracks follow the parts that differ between the two projects. Returns the pads that lost one.
fn bring(old: &Project, next: &mut Arc<Project>) -> Res<BTreeSet<String>> {
    let Some(was) = &old.board else {
        return Ok(BTreeSet::new());
    };
    let mut b = board(next)?.clone();
    let still = (was.footprints.iter()).all(|(id, f)| {
        let same = |g: &Placed| (f.at, f.rot, f.back) == (g.at, g.rot, g.back);
        b.footprints.get(id).is_none_or(same)
    });
    if still {
        return Ok(BTreeSet::new());
    }
    let rest: Project = Project {
        board: None,
        ..(**next).clone()
    };
    let drc = std::cell::OnceCell::new();
    let faults = |base: &Board, new: &[Track]| {
        let drc = drc.get_or_init(|| {
            Drc::new(&Project {
                board: Some(base.clone()),
                ..rest.clone()
            })
        });
        let hits = new.iter().map(|t| drc.clearance(Copper::Track(t)).len());
        hits.sum()
    };
    let left = carry::carry(was, &mut b, faults);
    tidy::tidy(was, &mut b);
    let now = board_mut(next)?;
    if *now != b {
        *now = b;
    }
    Ok(left)
}

fn shift_parts(next: &mut Arc<Project>, q: ShiftP) -> Res<Value> {
    let on = shift::Selection::new(next, &q.items)?;
    if !on.sheets.is_empty() {
        return Err(bad(
            "items",
            "Only items on the board can be moved this way",
        ));
    }
    shift::check_locked(next, &q.items)?;
    let old = next.clone();
    let turns = i32::from(q.quarter_turns.unwrap_or(0));
    if turns > 3 {
        return Err(bad("quarter_turns", "Use 0 to 3 quarter turns"));
    }
    let angle = q.angle.unwrap_or_default().0.rem_euclid(360_000);
    let turn = Angle((turns * 90_000 + angle) % 360_000);
    let b = board_mut(next)?;
    shift::slide_board(b, &on, q.by.unwrap_or_default())?;
    let at: Vec<Pt> = (on.footprints.iter())
        .filter_map(|id| Some(b.footprints.get(id)?.at))
        .collect();
    let mid = |f: fn(&Pt) -> i64| {
        let v = at.iter().map(f);
        v.clone().min().zip(v.max()).map_or(0, |(a, z)| (a + z) / 2)
    };
    let c = Pt::new(mid(|p| p.x.0), mid(|p| p.y.0));
    for id in &on.footprints {
        if let Some(f) = b.footprints.get_mut(id).filter(|_| turn.0 > 0) {
            f.at = place(f.at - c, c, turn, false);
            f.rot = Angle((f.rot.0.rem_euclid(360_000) + turn.0) % 360_000);
        }
    }
    let left = if q.tracks.unwrap_or(true) {
        bring(&old, next)?
    } else if let Some(b) = old.board.as_ref().filter(|_| old != *next) {
        carry::hanging(b, &on.footprints)
    } else {
        BTreeSet::new()
    };
    report(&old, next, &on.footprints, left)
}
/// What moving parts did to the board: the same words after every command that moves some.
pub(crate) fn report(
    old: &Project,
    next: &Project,
    parts: &BTreeSet<FootprintId>,
    left: BTreeSet<String>,
) -> Res<Value> {
    let (b, was) = (board(next)?, board(old)?);
    let drc = Drc::new(next);
    let mut clashes: Vec<Finding> = Vec::new();
    for t in (b.tracks.iter()).filter(|(id, t)| was.tracks.get(id) != Some(*t)) {
        clashes.extend(drc.clearance(Copper::Track(t.1)));
    }
    for v in (b.vias.iter()).filter(|(id, v)| was.vias.get(id) != Some(*v)) {
        clashes.extend(drc.clearance(Copper::Via(v.1)));
    }
    for id in parts {
        let pads = b.footprints.get(id).map(|f| &f.footprint.pads);
        let names: BTreeSet<&str> = pads
            .into_iter()
            .flatten()
            .map(|p| p.number.as_str())
            .collect();
        for n in names {
            // Pads of one part may be closer than the rule.
            let own = |f: &Finding| {
                f.subjects
                    .iter()
                    .any(|i| matches!(i, Item::Pad(o, _) if o == id))
            };
            clashes.extend(
                drc.clearance(Copper::Pad(*id, n))
                    .into_iter()
                    .filter(|f| !own(f)),
            );
        }
    }
    // Parts still beside the board are not on its edge.
    let far = |f: &Finding| f.code.contains("edge");
    clashes.retain(|f| !far(f) || f.at.is_some_and(|q| near_board(b, q)));
    clashes.dedup();
    clashes.truncate(50);
    let mut out = json!({"left_behind": left, "clashes": clashes, "overlaps": overlaps(b, parts)});
    let open = opened(old, next);
    if !open.is_empty() {
        out["opened"] = json!(open);
    }
    Ok(out)
}
fn near_board(b: &Board, q: Pt) -> bool {
    edges(b)
        .iter()
        .any(|(a, z)| cc_geom::dist_pt_seg(q, *a, *z) < 1e6)
}
/// The parts a command is about, and the names of those that must stay.
fn chosen(
    p: &Project,
    items: Option<Vec<Item>>,
    outside: bool,
) -> Res<(Vec<FootprintId>, Vec<String>)> {
    let b = board(p)?;
    let named = items.is_some();
    let ids: BTreeSet<FootprintId> = match items {
        Some(items) => shift::Selection::new(p, &items)?.footprints,
        None => {
            let edge = edges(b);
            let out = |f: &Placed| !outside || !inside(&edge, middle(f));
            let all = b.footprints.iter().filter(|x| out(x.1));
            all.map(|x| *x.0).collect()
        }
    };
    let mut stay = Vec::new();
    let mut go = Vec::new();
    for id in ids {
        let Some(f) = b.footprints.get(&id) else {
            continue;
        };
        if f.locked || !carry::hanging(b, &[id].into()).is_empty() {
            stay.push(f.designator.clone());
        } else {
            go.push(id);
        }
    }
    if named && go.is_empty() {
        let text = if stay.is_empty() {
            "Give at least one part".into()
        } else {
            format!(
                "{}: locked parts and parts with tracks stay. Unlock them or remove their tracks first",
                stay.join(", ")
            )
        };
        return Err(bad("items", text));
    }
    Ok((go, stay))
}

// --- Geometry of parts ---
fn flip(l: LayerId, back: bool) -> LayerId {
    match (back, l) {
        (true, F_CU) => B_CU,
        (true, B_CU) => F_CU,
        _ => l,
    }
}
fn on_layer(f: &Placed, p: &Pad, l: LayerId) -> bool {
    p.drill.is_some() || p.layers.iter().any(|x| flip(*x, f.back) == l)
}
/// A point of the board as the footprint sees it.
fn local(f: &Placed, q: Pt) -> Pt {
    let turn = Angle(-f.rot.0.rem_euclid(360_000));
    let d = place(q - f.at, Pt::default(), turn, false);
    if f.back { Pt::new(-d.x.0, d.y.0) } else { d }
}
fn on_pad(f: &Placed, p: &Pad, q: Pt) -> bool {
    let turn = Angle(-p.rot.0.rem_euclid(360_000));
    let d = place(local(f, q) - p.at, Pt::default(), turn, false);
    if let PadShape::Polygon(v) = &p.shape
        && v.len() > 2
    {
        return in_ring(d, v);
    }
    let (w, h) = (p.size.x.0 as f64 / 2.0 + 3.0, p.size.y.0 as f64 / 2.0 + 3.0);
    let (x, y) = (d.x.0.abs() as f64, d.y.0.abs() as f64);
    match p.shape {
        PadShape::Round => (x / w).powi(2) + (y / h).powi(2) <= 1.0,
        _ => x <= w && y <= h,
    }
}
type Rect = (Pt, Pt);
fn bounds(pts: impl IntoIterator<Item = Pt>) -> Option<Rect> {
    let boxes = pts.into_iter().map(|q| (q, q));
    boxes.reduce(shift::around)
}
/// The room a footprint needs around its origin: its courtyard, or a margin around what is drawn.
fn courtyard(f: &Footprint) -> Rect {
    let points = |d: &Drawing| -> Vec<Pt> {
        match &d.kind {
            DrawingKind::Seg(s) => flatten(s),
            DrawingKind::Circle { c, r } => {
                let r = Pt { x: *r, y: *r };
                vec![*c - r, *c + r]
            }
            DrawingKind::Poly(p) => p.outer.clone(),
            DrawingKind::Text { .. } => Vec::new(),
        }
    };
    let yard = f.drawings.iter().filter(|d| [46, 47].contains(&d.layer.0));
    if let Some(r) = bounds(yard.flat_map(points)) {
        return r;
    }
    let pads = f.pads.iter().flat_map(|p| {
        let (w, h) = (p.size.x.0 / 2, p.size.y.0 / 2);
        let v = match &p.shape {
            PadShape::Polygon(v) => v.clone(),
            _ => vec![
                Pt::new(-w, -h),
                Pt::new(w, -h),
                Pt::new(w, h),
                Pt::new(-w, h),
            ],
        };
        v.into_iter().map(|q| place(q, p.at, p.rot, false))
    });
    let (lo, hi) = bounds(pads.chain(f.drawings.iter().flat_map(points))).unwrap_or_default();
    let m = Pt::mm(0.25, 0.25);
    (lo - m, hi + m)
}
/// The corners of the courtyard on the board.
fn corners(f: &Placed) -> [Pt; 4] {
    let (lo, hi) = courtyard(&f.footprint);
    let v = [lo, Pt { x: hi.x, y: lo.y }, hi, Pt { x: lo.x, y: hi.y }];
    v.map(|q| place(q, f.at, f.rot, f.back))
}
pub(crate) fn world(f: &Placed) -> Rect {
    bounds(corners(f)).unwrap_or((f.at, f.at))
}
fn middle(f: &Placed) -> Pt {
    let (lo, hi) = world(f);
    Pt::new((lo.x.0 + hi.x.0) / 2, (lo.y.0 + hi.y.0) / 2)
}
/// Which sides of the board the part takes: top, bottom.
fn sides(f: &Placed) -> [bool; 2] {
    let through = f.footprint.pads.iter().any(|p| p.drill.is_some());
    [through || !f.back, through || f.back]
}
/// Pairs of parts whose courtyards overlap, where one of them is in `ids`.
fn overlaps(b: &Board, ids: &BTreeSet<FootprintId>) -> Vec<(FootprintId, FootprintId)> {
    let all: Vec<_> = (b.footprints.iter())
        .map(|(id, f)| (*id, sides(f), world(f), corners(f)))
        .collect();
    let mut out = Vec::new();
    for x in all.iter().filter(|x| ids.contains(&x.0)) {
        for y in &all {
            let twice = x.0 == y.0 || ids.contains(&y.0) && y.0 < x.0;
            let near =
                x.2.0.x < y.2.1.x && y.2.0.x < x.2.1.x && x.2.0.y < y.2.1.y && y.2.0.y < x.2.1.y;
            let side = (0..2).any(|i| x.1[i] && y.1[i]);
            if !twice && near && side && meet(&x.3, &y.3) {
                out.push((x.0, y.0));
            }
        }
    }
    out
}
/// Do two rectangles in any direction overlap by more than a hair?
fn meet(a: &[Pt; 4], b: &[Pt; 4]) -> bool {
    let apart = |a: &[Pt; 4], b: &[Pt; 4]| {
        [(0, 1), (1, 2)].into_iter().any(|(i, k)| {
            let d = a[k] - a[i];
            let (x, y) = (d.x.0 as f64, d.y.0 as f64);
            let long = x.hypot(y).max(1.0);
            let span = |v: &[Pt; 4]| {
                let at = v.map(|q| (q.x.0 as f64 * x + q.y.0 as f64 * y) / long);
                let lo = at.iter().copied().fold(f64::MAX, f64::min);
                (lo, at.iter().copied().fold(f64::MIN, f64::max))
            };
            let (p, q) = (span(a), span(b));
            p.0 >= q.1 - 1000.0 || q.0 >= p.1 - 1000.0
        })
    };
    !apart(a, b) && !apart(b, a)
}
/// Every line of the board edge and its cut-outs.
fn edges(b: &Board) -> Vec<(Pt, Pt)> {
    let cuts = b.drawings.values().filter(|d| d.layer == EDGE);
    let mut out = Vec::new();
    for d in b.outline.iter().chain(cuts) {
        let mut ring = |v: &[Pt]| {
            out.extend((0..v.len()).map(|i| (v[i], v[(i + 1) % v.len()])));
        };
        match &d.kind {
            DrawingKind::Seg(s) => out.extend(flatten(s).windows(2).map(|w| (w[0], w[1]))),
            DrawingKind::Circle { c, r } => {
                let at = |i: i32| place(Pt::new(r.0, 0), *c, Angle(i * 10_000), false);
                ring(&(0..36).map(at).collect::<Vec<_>>());
            }
            DrawingKind::Poly(p) => std::iter::once(&p.outer)
                .chain(&p.holes)
                .for_each(|v| ring(v)),
            DrawingKind::Text { .. } => {}
        }
    }
    out
}
/// Even-odd, so cut-outs are outside.
fn inside(edges: &[(Pt, Pt)], q: Pt) -> bool {
    let (x, y) = (q.x.0 as f64, q.y.0 as f64);
    let hits = edges.iter().filter(|(a, b)| {
        (a.y > q.y) != (b.y > q.y) && {
            let k = (y - a.y.0 as f64) / (b.y.0 - a.y.0) as f64;
            x < a.x.0 as f64 + k * (b.x.0 - a.x.0) as f64
        }
    });
    hits.count() % 2 == 1
}
#[cfg(test)]
mod exact_tests;
#[cfg(test)]
mod tests;
