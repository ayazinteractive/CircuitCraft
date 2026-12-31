//! The hand tools: their options in the right dock, and the commands behind what the canvas reports.
use super::{Window, action, copper_layers, ground, length_row, local, mm, parts, rules, stale};
use crate::state::AppState;
use cc_canvas::board::{self, Event, Piece, Slide};
use cc_canvas::net_label;
use cc_look::Tokens;
use cc_model::*;
use cc_ui::{dock, forms, shell::Tone};
use egui::Ui;
use serde_json::{Value, json};
use std::sync::Arc;

/// Every tool: its id, its name, and what to do with it in one or two sentences.
const TOOLS: [(&str, &str, &str); 19] = [
    ("select", "Select", ""),
    (
        "place",
        "Place parts",
        "Click where the part goes; the next one follows in the order of the schematic.\nR: rotate   F: flip   Esc: stop",
    ),
    (
        "track",
        "Route track",
        "Click a pad, via or track to start, and copper of the same net to end. A double click ends it anywhere.\nV: via   Tab: width\nSpace: other bend   Backspace: back",
    ),
    (
        "pair",
        "Differential pair",
        "Click a pad of each net, then draw the center line. A double click ends it.\nSpace: other bend   Backspace: back",
    ),
    (
        "tune",
        "Tune length",
        "Click a track of the net, then enter its target length.",
    ),
    (
        "via",
        "Via",
        "Click to place a via. On copper it takes the net of that copper.",
    ),
    (
        "zone",
        "Copper zone",
        "Click the corners. Enter or a click on the first corner closes the zone.",
    ),
    (
        "keepout",
        "Keepout",
        "Click the corners of the area that must stay free of copper.",
    ),
    (
        "stitch",
        "Stitch zones",
        "Vias join the zones of a net where they overlap. Draw an area, or stitch everywhere.",
    ),
    (
        "area",
        "Rule area",
        "Click the corners of the area the rule is for.",
    ),
    (
        "outline",
        "Board outline",
        "Click the corners of the board, or enter its size. A switches between lines and arcs.",
    ),
    (
        "cutout",
        "Cut-out",
        "Click the corners of the opening in the board. A switches between lines and arcs.",
    ),
    (
        "line",
        "Line",
        "Click point after point. A double click or Esc ends the line.",
    ),
    ("rect", "Rectangle", "Click two opposite corners."),
    (
        "circle",
        "Circle",
        "Click the center, then a point on the circle.",
    ),
    ("text", "Text", "Click where the middle of the text goes."),
    ("hole", "Mounting hole", "Click where the hole goes."),
    (
        "measure",
        "Measure",
        "Click two points. On copper it also shows the space between the two shapes.",
    ),
    (
        "dimension",
        "Dimension",
        "Click what to measure, then where the figure goes. Ends on pads, holes, vias, parts and corners of the board follow them.",
    ),
];

/// What the tools remember between uses.
pub struct Options {
    /// Chosen track width; `None` follows the design rules.
    pub width: Option<Nm>,
    /// The width the rules ask for, and what it was worked out for.
    by_rule: Option<(Arc<Project>, Option<NetName>, LayerId, Nm)>,
    /// A new track removes the old connection between its ends.
    replace: bool,
    /// After a via in mid-track: where the whole track started, and what is drawn of it.
    leg: Option<((LayerId, Pt), Vec<Item>)>,
    /// Where the width and layer list is open.
    popup: Option<egui::Pos2>,
    /// Net of new zones and stitches; `None` is the ground net.
    net: Option<NetName>,
    /// Layers of new zones; empty means the active one.
    layers: Vec<LayerId>,
    pitch: Nm,
    /// Layer and line width of new drawings.
    draw: (LayerId, Nm),
    text: String,
    height: Nm,
    drill: Nm,
    /// Copper around the hole; 0 for none.
    ring: Nm,
    target: Nm,
    /// The length the last `route.tune` reported, and the project it is true for.
    pub tuned: Option<(Arc<Project>, NetName, Nm)>,
    /// One of `DIMENSIONS`, and the height of the figure.
    dimension: (usize, Nm),
    /// The project with the dimension being drawn, and what it was worked out for.
    shown: Option<(Arc<Project>, Value, Option<Arc<Project>>)>,
}
const DIMENSIONS: [(&str, &str); 5] = [
    ("aligned", "Shortest distance"),
    ("horizontal", "Horizontal"),
    ("vertical", "Vertical"),
    ("radius", "Radius"),
    ("hole", "Hole diameter"),
];
impl Default for Options {
    fn default() -> Self {
        Options {
            width: None,
            by_rule: None,
            replace: true,
            leg: None,
            popup: None,
            net: None,
            layers: Vec::new(),
            pitch: Nm(2_500_000),
            draw: (F_SILK, Nm(150_000)),
            text: "Text".into(),
            height: Nm(1_500_000),
            drill: Nm(3_200_000),
            ring: Nm(0),
            target: Nm(0),
            tuned: None,
            dimension: (0, Nm(1_000_000)),
            shown: None,
        }
    }
}

/// Makes a tool active. false: there is no such tool.
pub fn start(s: &mut AppState, tool: &str) -> bool {
    if !TOOLS.iter().any(|t| t.0 == tool) {
        return false;
    }
    local(|l| l.tools.popup = None);
    s.board.tool = tool.into();
    s.board.draft.clear();
    s.board.arc = false;
    if !["select", "tune", "measure"].contains(&tool) {
        s.board.selected.clear();
    }
    true
}
pub fn stop(s: &mut AppState) {
    let area = s.board.tool == "area";
    start(s, "select");
    if area && local(|l| l.rule.is_some()) {
        // Back to the rule the area was drawn for.
        local(|l| l.window = Some(Window::Rules));
    }
}

/// Works out the width of the next track, so the preview shows what the command will draw.
pub fn prepare(s: &mut AppState) {
    s.board.width = Nm(0);
    s.board.round = local(|l| l.tools.dimension.0 > 2);
    s.board.no_hint = local(|l| l.tools.popup.is_some());
    if s.board.draft.is_empty() {
        local(|l| l.tools.leg = None);
    }
    s.board.stamp = match s.board.tool.as_str() {
        "text" => Some(text_drawing(Pt::default())),
        "hole" => local(|l| {
            let r = Nm(l.tools.drill.0 / 2 + l.tools.ring.0);
            let kind = DrawingKind::Circle {
                c: Pt::default(),
                r,
            };
            let (layer, width) = (EDGE, Nm(100_000));
            Some(Drawing { layer, width, kind })
        }),
        _ => None,
    };
    if s.board.tool != "track" {
        return;
    }
    if let Some(w) = local(|l| l.tools.width) {
        s.board.width = w;
        return;
    }
    let p = s.session.project().clone();
    let Some(b) = &p.board else { return };
    let (net, layer) = (s.board.track_net(b), s.board.active);
    let known = local(|l| {
        let (q, n, y, w) = l.tools.by_rule.as_ref()?;
        (Arc::ptr_eq(q, &p) && *n == net && *y == layer).then_some(*w)
    });
    s.board.width = known.unwrap_or_else(|| {
        let at = s.board.draft.first().copied().unwrap_or_default();
        let w = rule_width(&p, b, &net, layer, at).unwrap_or_default();
        local(|l| l.tools.by_rule = Some((p.clone(), net, layer, w)));
        w
    });
}
/// Asks the command itself, on a board that has nothing but its layers and rules.
fn rule_width(p: &Project, b: &Board, net: &Option<NetName>, l: LayerId, at: Pt) -> Option<Nm> {
    let bare = Project {
        board: Some(Board {
            layers: b.layers.clone(),
            ..Default::default()
        }),
        rules: p.rules.clone(),
        classes: p.classes.clone(),
        ..Default::default()
    };
    let mut copy = cc_engine::Session::new(bare);
    let mut q = json!({"layer": l, "path": [at, at + Pt::mm(1.0, 0.0)]});
    if let Some(n) = net {
        q["net"] = json!(n);
    }
    copy.execute("route.track", &q).ok()?;
    let b = copy.project().board.as_ref()?;
    b.tracks.values().next().map(|t| t.width)
}

fn dimension(points: &[Pt]) -> Option<Value> {
    let (kind, height) = local(|l| l.tools.dimension);
    let (at, ends) = points.split_last()?;
    let mut q =
        json!({"kind": DIMENSIONS.get(kind)?.0, "from": ends.first()?, "at": at, "height": height});
    if let Some(to) = ends.get(1) {
        q["to"] = json!(to);
    }
    Some(q)
}
/// Shows the dimension being drawn as the last click would leave it: the command itself runs on a copy.
pub fn preview(s: &mut AppState) {
    let ready = s.board.tool == "dimension" && s.board.draft.len() == s.board.ends();
    let Some(at) = s.board.cursor.filter(|_| ready) else {
        local(|l| l.tools.shown = None);
        return;
    };
    let Some(q) = dimension(&[s.board.draft.as_slice(), &[at]].concat()) else {
        return;
    };
    let p = s.session.project().clone();
    let known = local(|l| l.tools.shown.take()).filter(|x| Arc::ptr_eq(&x.0, &p) && x.1 == q);
    let shown = known.map(|x| x.2).unwrap_or_else(|| {
        let mut copy = s.session.clone();
        copy.execute("board.dimension", &q).ok()?;
        Some(copy.project().clone())
    });
    s.board.preview = shown.clone();
    local(|l| l.tools.shown = Some((p, q, shown)));
}
fn text_drawing(at: Pt) -> Drawing {
    local(|l| {
        let (o, rot) = (&l.tools, Angle(0));
        let kind = DrawingKind::Text {
            at,
            text: o.text.clone(),
            height: o.height,
            rot,
        };
        // Text is not made on copper.
        let layer = if o.draw.0.0 <= B_CU.0 || o.draw.0 == EDGE {
            F_SILK
        } else {
            o.draw.0
        };
        let width = Nm(o.height.0 / 8);
        Drawing { layer, width, kind }
    })
}
pub(super) fn track_command(
    s: &AppState,
    layer: LayerId,
    net: &Option<NetName>,
    path: &[Pt],
) -> (String, Value) {
    let mut p = json!({"layer": layer, "path": path});
    if let Some(n) = net {
        p["net"] = json!(n);
    }
    if let Some(w) = local(|l| l.tools.width) {
        p["width"] = json!(w);
    }
    let id = if s.prefs.push {
        "route.push"
    } else {
        "route.track"
    };
    (id.into(), p)
}
/// Ends the track being drawn with a via at the pointer and goes on from there on the next copper layer.
pub fn via_here(s: &mut AppState) {
    let p = s.session.project().clone();
    let Some(b) = &p.board else { return };
    let Some(mut path) = s.board.track_path() else {
        return;
    };
    path.dedup();
    let Some(&at) = path.last() else { return };
    let net = s.board.track_net(b);
    let mut cmds = Vec::new();
    if path.len() > 1 {
        cmds.push(track_command(s, s.board.active, &net, &path));
    }
    let mut via = json!({"at": at});
    if let Some(n) = &net {
        via["net"] = json!(n);
    }
    cmds.push(("route.via".into(), via));
    if let Some(v) = s.batch(&cmds) {
        let start = (s.board.active, path[0]);
        local(|l| {
            let leg = l.tools.leg.get_or_insert((start, Vec::new()));
            leg.1.extend(v.iter().flat_map(made));
        });
        super::step_layer(s, 1);
        s.board.draft = vec![at];
    }
}

/// The tracks and the via in the answer of a routing command.
fn made(v: &Value) -> Vec<Item> {
    let ids = serde_json::from_value::<Vec<TrackId>>(v["ids"].clone()).unwrap_or_default();
    let via = serde_json::from_value::<ViaId>(v["id"].clone()).ok();
    let tracks = ids.into_iter().map(Item::Track);
    tracks.chain(via.map(Item::Via)).collect()
}
fn piece_command(s: &AppState, q: &Piece, push: bool) -> (String, Value) {
    let (id, mut p) = track_command(s, q.layer, &q.net, &q.path);
    p["width"] = json!(q.width);
    (if push { id } else { "route.track".into() }, p)
}
/// Runs the commands, and takes them back if a net lost a connection by them; that net is the error.
fn batch_uncut(s: &mut AppState, cmds: &[(String, Value)]) -> Option<Result<Vec<Value>, NetName>> {
    let before = s.session.clone();
    let v = s.batch(cmds)?;
    let boards = (before.project().board.as_ref()).zip(s.session.project().board.as_ref());
    let Some(net) = boards.and_then(|(old, new)| Slide::cut(old, new)) else {
        return Some(Ok(v));
    };
    s.session = before;
    Some(Err(net))
}
/// Draws the track. The connection it takes the place of goes away in the same step.
fn finish_track(s: &mut AppState, layer: LayerId, net: Option<NetName>, path: Vec<Pt>) {
    let p = s.session.project().clone();
    let Some((b, end)) = p.board.as_ref().zip(path.last()) else {
        return;
    };
    let (replace, leg) = local(|l| (l.tools.replace, l.tools.leg.take()));
    let (from, drawn) = leg.clone().unwrap_or(((layer, path[0]), Vec::new()));
    let old = net.as_ref().filter(|_| replace);
    let old = old.and_then(|n| board::replaced(b, n, from, (layer, *end), &drawn));
    let mut cmds = Vec::new();
    if let Some((gone, rest)) = &old {
        cmds.push(("edit.delete".to_string(), json!({"items": gone})));
        cmds.extend(rest.iter().map(|q| piece_command(s, q, false)));
    }
    cmds.push(track_command(s, layer, &net, &path));
    let mut kept = false;
    let done = if old.is_some() {
        let r = batch_uncut(s, &cmds);
        kept = matches!(r, Some(Err(_)));
        r.is_some()
    } else {
        s.batch(&cmds).is_some()
    };
    let done = if kept {
        s.batch(&cmds[cmds.len() - 1..]).is_some()
    } else {
        done
    };
    if !done {
        // The corners stay, so the last one can be placed somewhere else.
        s.board.draft = path[..path.len() - 1].to_vec();
        local(|l| l.tools.leg = leg);
    } else if kept {
        s.notice = Some("The old track stays: other copper is connected through it".into());
    } else if old.is_some() {
        s.notice = Some("The new track replaced the old one".into());
    }
}
fn slide_commands(s: &AppState, q: &Slide) -> Vec<(String, Value)> {
    let mut cmds = Vec::new();
    if !q.remove.is_empty() {
        let items: Vec<_> = q.remove.iter().copied().map(Item::Track).collect();
        cmds.push(("edit.delete".to_string(), json!({"items": items})));
    }
    if let Some((id, by)) = q.via {
        let p = json!({"items": [Item::Via(id)], "by": by});
        cmds.push(("edit.move".into(), p));
    }
    cmds.extend(q.pieces.iter().map(|x| piece_command(s, x, true)));
    cmds
}
/// Why the via cannot go there.
fn blocked(s: &AppState, q: &Slide) -> Option<String> {
    let mut trial = s.session.clone();
    if let Err(e) = trial.batch(&slide_commands(s, q)) {
        return Some(e.message);
    }
    let (old, new) = (s.session.project(), trial.project());
    if let Some(net) = old
        .board
        .as_ref()
        .zip(new.board.as_ref())
        .and_then(|(a, b)| Slide::cut(a, b))
    {
        return Some(format!(
            "it would cut a connection of net {}",
            net_label(&net)
        ));
    }
    cc_engine::added_fault(old, new).map(|f| f.message)
}
/// The drag of a via, or as far on its way as there is room, and what stopped it.
fn with_room(s: &AppState, q: Slide) -> (Option<Slide>, Option<String>) {
    let Some((id, by)) = q.via else {
        return (Some(q), None);
    };
    let Some(why) = blocked(s, &q) else {
        return (Some(q), None);
    };
    let p = s.session.project();
    let part = |k: f64| {
        // Places in whole hundredths of a millimetre.
        let on = |v: Nm| (v.0 as f64 * k / 1e4).round() as i64 * 10_000;
        let by = Pt::new(on(by.x), on(by.y));
        let q = p.board.as_ref().filter(|_| by != Pt::default());
        q.and_then(|b| board::slide_via(b, id, by))
    };
    let (mut ok, mut bad, mut best) = (0.0, 1.0, None);
    for _ in 0..8 {
        let k = (ok + bad) / 2.0;
        match part(k).filter(|q| blocked(s, q).is_none()) {
            Some(q) => (ok, best) = (k, Some(q)),
            None => bad = k,
        }
    }
    (best, Some(why))
}
/// Puts a dragged track or via in its new place, together with what follows it. A via stops where it would break a
/// design rule.
pub(super) fn slide(s: &mut AppState, q: Slide) {
    let (q, why) = with_room(s, q);
    let Some(q) = q else {
        s.notice = why.map(|w| format!("Not moved: {w}"));
        return;
    };
    let cmds = slide_commands(s, &q);
    let v = match batch_uncut(s, &cmds) {
        Some(Ok(v)) => v,
        Some(Err(net)) => {
            let net = net_label(&net);
            s.notice = Some(format!(
                "Not moved: it would cut a connection of net {net}. Drag less far, or move the copper around it first."
            ));
            return;
        }
        None => return,
    };
    if let Some(w) = why {
        s.notice = Some(format!(
            "The via stopped where there is room. Further on: {w}"
        ));
    }
    let new: Vec<_> = v.iter().flat_map(made).collect();
    let b = s.session.project().board.as_ref();
    if let Some((b, (x, y))) = b.zip(q.main) {
        let is = |i: &Item| match i {
            Item::Track(id) => matches!(b.tracks.get(id).map(|t| &t.seg),
                Some(Seg::Line { a, b }) if (*a, *b) == (x, y) || (*b, *a) == (x, y)),
            _ => false,
        };
        s.board.selected = new.into_iter().filter(is).collect();
    }
}
/// A closed line of the "outline" or "cutout" tool.
fn edge(s: &mut AppState, path: Vec<Seg>) {
    if s.board.tool == "outline" {
        if s.run("board.outline_path", json!({"path": path})).is_some() {
            stop(s);
            return;
        }
    } else {
        let ring: Vec<Pt> = path.iter().flat_map(open_points).collect();
        let b = s.session.project().board.as_ref();
        let around: Vec<Pt> = b
            .and_then(board::outline_segs)
            .map_or(Vec::new(), |v| v.iter().flat_map(open_points).collect());
        let clear = |q: &Pt| {
            let mut sides = (0..around.len()).map(|i| (around[i], around[(i + 1) % around.len()]));
            cc_geom::in_ring(*q, &around)
                && !sides.any(|(a, b)| cc_geom::dist_pt_seg(*q, a, b) < 100_000.0)
        };
        let inside = around.is_empty() || ring.iter().all(clear);
        if !inside {
            s.notice = Some("A cut-out must lie inside the board and not touch its edge".into());
        } else {
            let holes: Vec<Vec<Pt>> = Vec::new();
            let kind = DrawingKind::Poly(Poly { outer: ring, holes });
            let p = json!({"layer": EDGE, "width": Nm(100_000), "kind": kind});
            if s.run("board.shape", p).is_some() {
                return;
            }
        }
    }
    s.board.resume(&path);
}
/// The points of a segment without its last one, which the next segment starts with.
fn open_points(s: &Seg) -> Vec<Pt> {
    let mut v = board::seg_pts(s);
    v.pop();
    v
}

/// Runs the command behind a canvas event.
pub fn apply(s: &mut AppState, e: Event) {
    let o = |f: fn(&Options) -> Value| local(|l| f(&l.tools));
    match e {
        Event::Select(i) => s.board.selected = i.into_iter().collect(),
        Event::Moved { footprint, to } => {
            let b = s.session.project().board.as_ref();
            let from = b.and_then(|b| Some(b.footprints.get(&footprint)?.at));
            if let Some(from) = from {
                parts::shift(s, &[Item::Footprint(footprint)], to - from, 0);
            }
        }
        Event::MovedItems { items, by } => {
            parts::shift(s, &items, by, 0);
        }
        Event::TrackDone { layer, net, path } => {
            finish_track(s, layer, net, path);
        }
        Event::Slide(q) => slide(s, q),
        Event::Edge(path) => edge(s, path),
        Event::Refused(why) => s.notice = Some(why),
        Event::PairDone { a, b, layer, path } => {
            let p = json!({"a": a, "b": b, "layer": layer, "path": path});
            if s.run("route.pair", p).is_none() {
                s.board.draft = path[..path.len() - 1].to_vec();
            }
        }
        Event::Via(at) => {
            let mut p = json!({"at": at});
            if let Some(n) = &s.board.hover_net {
                p["net"] = json!(n);
            }
            s.run("route.via", p);
        }
        Event::Click(at) if s.board.tool == "place" => parts::put(s, at),
        Event::Click(at) if s.board.tool == "hole" => {
            let mut p = o(|o| json!({"drill": o.drill, "size": o.drill + o.ring + o.ring}));
            p["at"] = json!(at);
            s.run("board.hole", p);
        }
        Event::Click(at) => {
            if local(|l| l.tools.text.trim().is_empty()) {
                s.notice = Some("Enter the text in the panel on the right first".into());
                return;
            }
            s.run("board.shape", json!(text_drawing(at)));
        }
        Event::Shape(kind) => {
            let (layer, width) = local(|l| l.tools.draw);
            s.run(
                "board.shape",
                json!({"layer": layer, "width": width, "kind": kind}),
            );
        }
        Event::Dimension(points) => {
            if let Some(q) = dimension(&points) {
                s.run("board.dimension", q);
            }
        }
        Event::Area(ring) => area(s, ring),
        Event::Menu(id) => drop(action(s, &id)),
    }
}
fn area(s: &mut AppState, ring: Vec<Pt>) {
    match s.board.tool.clone().as_str() {
        "area" => {
            local(|l| {
                l.rule
                    .get_or_insert_with(rules::Draft::new_area)
                    .set_area(ring)
            });
            stop(s);
        }
        "stitch" => stitch(s, Some(ring)),
        kind => {
            let keepout = kind == "keepout";
            let mut p = json!({"layers": zone_layers(s), "outline": &ring, "keepout": keepout});
            if !keepout {
                p["net"] = json!(zone_net(s));
            }
            let mut cmds = vec![("zone.set".to_string(), p)];
            if !keepout {
                cmds.push(("pour.fill".into(), json!({})));
            }
            if s.batch(&cmds).is_none() {
                s.board.draft = ring;
            }
        }
    }
}
fn stitch(s: &mut AppState, area: Option<Vec<Pt>>) {
    let mut p = json!({"net": zone_net(s), "pitch": local(|l| l.tools.pitch)});
    if let Some(a) = area {
        p["area"] = json!(a);
    }
    let cmds = [
        ("pour.stitch".to_string(), p),
        ("pour.fill".into(), json!({})),
    ];
    if let Some(v) = s.batch(&cmds) {
        let n = v.first().map_or(0, |v| v["vias"].as_u64().unwrap_or(0));
        s.notice = Some(format!(
            "{} placed",
            cc_look::text::count(n as usize, "via")
        ));
    }
}
fn zone_net(s: &AppState) -> NetName {
    local(|l| l.tools.net.clone()).unwrap_or_else(|| ground(s))
}
fn zone_layers(s: &AppState) -> Vec<LayerId> {
    let v = local(|l| l.tools.layers.clone());
    if v.is_empty() {
        vec![s.board.active]
    } else {
        v
    }
}

/// A choice of one layer out of `layers`.
pub fn layer_row(ui: &mut Ui, label: &str, layers: &[&Layer], value: &mut LayerId) -> bool {
    let names: Vec<_> = layers.iter().map(|l| l.name.as_str()).collect();
    let mut i = layers
        .iter()
        .position(|l| l.id == *value)
        .unwrap_or(usize::MAX);
    let hit = forms::choice_row(ui, label, &names, &mut i);
    if let Some(l) = layers.get(i).filter(|_| hit) {
        *value = l.id;
    }
    hit
}
pub fn net_row(ui: &mut Ui, label: &str, value: &mut Option<NetName>) -> bool {
    let mut nets: Vec<_> = local(|l| l.nets.iter().cloned().collect());
    if let Some(n) = value.as_ref().filter(|n| !nets.contains(n)) {
        nets.push(n.clone());
    }
    let names: Vec<_> = nets.iter().map(net_label).collect();
    let mut i = nets
        .iter()
        .position(|n| Some(n) == value.as_ref())
        .unwrap_or(usize::MAX);
    let hit = forms::choice_row(ui, label, &names, &mut i);
    if hit {
        *value = nets.get(i).cloned();
    }
    hit
}
/// Check marks for the copper layers. The last one cannot be taken away.
pub fn layer_checks(ui: &mut Ui, b: &Board, layers: &mut Vec<LayerId>) -> bool {
    let mut hit = false;
    for l in copper_layers(b) {
        let mut on = layers.contains(&l.id);
        if forms::check_row(ui, &l.name, &mut on) {
            if on {
                layers.push(l.id);
                hit = true;
            } else if layers.len() > 1 {
                layers.retain(|x| *x != l.id);
                hit = true;
            }
        }
    }
    hit
}

/// The options of the active tool, in the right dock.
pub fn options(ui: &mut Ui, s: &mut AppState, b: &Board) {
    let tool = s.board.tool.clone();
    let (_, name, help) = TOOLS.iter().find(|t| t.0 == tool).unwrap_or(&TOOLS[0]);
    dock::title(ui, name, None);
    dock::empty(ui, help, None);
    let mut o = local(|l| std::mem::take(&mut l.tools));
    let mut run = None;
    dock::rows(ui, |ui| match tool.as_str() {
        "track" => {
            let mut w = Some(s.board.width).filter(|w| w.0 > 0);
            if length_row(ui, "Width", &mut w) {
                o.width = w.filter(|w| w.0 > 0);
            }
            if o.width.is_some() {
                if forms::push_button(ui, "Use the width of the rules", false) {
                    o.width = None;
                }
            } else {
                forms::info_row(ui, "", "from the design rules");
            }
            let copper: Vec<_> = copper_layers(b).collect();
            layer_row(ui, "Layer", &copper, &mut s.board.active);
            forms::check_row(ui, "Push other tracks aside", &mut s.prefs.push);
            forms::check_row(ui, "Replace the old track", &mut o.replace);
        }
        "place" => {
            let name = super::footprints(s)
                .first()
                .and_then(|id| b.footprints.get(id));
            forms::info_row(ui, "Part", name.map_or("—", |f| &f.designator));
            forms::info_row(ui, "Waiting", &parts::waiting().to_string());
        }
        "pair" => pair(ui, s),
        "tune" => run = tune_form(ui, s, &mut o),
        "via" => {
            let net = s.board.hover_net.as_ref().map_or("—", net_label);
            forms::info_row(ui, "Net", net);
            forms::info_row(ui, "Size", "from the design rules");
        }
        "zone" | "keepout" => {
            if tool == "zone" {
                let mut net = o.net.clone().or_else(|| local(|l| l.ground.clone()));
                if net_row(ui, "Net", &mut net) {
                    o.net = net;
                }
            }
            let mut layers = o.layers.clone();
            if layers.is_empty() {
                layers.push(s.board.active);
            }
            if layer_checks(ui, b, &mut layers) {
                o.layers = layers;
            }
        }
        "stitch" => {
            let mut net = o.net.clone().or_else(|| local(|l| l.ground.clone()));
            if net_row(ui, "Net", &mut net) {
                o.net = net;
            }
            let mut v = Some(o.pitch);
            if length_row(ui, "Distance", &mut v) {
                o.pitch = v.filter(|v| v.0 > 0).unwrap_or(o.pitch);
            }
            if forms::push_button(ui, "Stitch everywhere", true) {
                run = Some("stitch");
            }
        }
        "outline" => outline_size(ui, s, b),
        "cutout" => forms::info_row(ui, "Snap", &mm(super::grid(s))),
        "line" | "rect" | "circle" | "text" => {
            let text = tool == "text";
            if text {
                forms::text_row(ui, "Text", &mut o.text);
                let mut h = Some(o.height);
                if length_row(ui, "Height", &mut h) {
                    o.height = h.filter(|h| h.0 > 0).unwrap_or(o.height);
                }
            } else {
                let mut w = Some(o.draw.1);
                if length_row(ui, "Line width", &mut w) {
                    o.draw.1 = w.filter(|w| w.0 >= 0).unwrap_or(o.draw.1);
                }
            }
            if text && o.draw.0.0 <= B_CU.0 {
                o.draw.0 = F_SILK;
            }
            layer_row(ui, "Layer", &drawing_layers(b, text), &mut o.draw.0);
        }
        "hole" => {
            let mut d = Some(o.drill);
            if length_row(ui, "Diameter", &mut d) {
                o.drill = d.filter(|d| d.0 > 0).unwrap_or(o.drill);
            }
            let mut r = Some(o.ring);
            if length_row(ui, "Copper ring", &mut r) {
                o.ring = r.filter(|r| r.0 >= 0).unwrap_or(o.ring);
            }
        }
        "dimension" => {
            let names = DIMENSIONS.map(|d| d.1);
            if forms::choice_row(ui, "Measure", &names, &mut o.dimension.0) {
                s.board.draft.clear();
            }
            let mut h = Some(o.dimension.1);
            if length_row(ui, "Text height", &mut h) {
                o.dimension.1 = h
                    .filter(|h| (100_000..=50_000_000).contains(&h.0))
                    .unwrap_or(o.dimension.1);
            }
        }
        "measure" => {
            if s.board.draft.is_empty() {
                forms::info_row(ui, "Snap", &mm(super::grid(s)));
            } else if let [a, z] = s.board.draft.as_slice() {
                let d = *z - *a;
                let len = cc_geom::dist(*a, *z).round() as i64;
                forms::info_row(ui, "Distance", &mm(Nm(len)));
                forms::info_row(ui, "dx", &mm(d.x));
                forms::info_row(ui, "dy", &mm(d.y));
            }
        }
        _ => {}
    });
    local(|l| l.tools = o);
    match run {
        Some("stitch") => stitch(s, None),
        Some(_) => drop(tune(s)),
        None => {}
    }
    if stale(b) {
        refill(ui, s);
    }
}
/// The message about zones that wait for a refill, with the button for it.
pub fn refill(ui: &mut Ui, s: &mut AppState) {
    dock::note(ui, Tone::Warning, "Zones are out of date with the board.");
    if dock::empty(ui, "", Some("Refill zones")) {
        action(s, "pour.fill");
    }
}
/// The layers a drawing can go on; text is not made on copper.
pub fn drawing_layers(b: &Board, text: bool) -> Vec<&Layer> {
    let ok = |l: &&Layer| match l.kind {
        LayerKind::Dielectric | LayerKind::Paste | LayerKind::Edge => false,
        LayerKind::Copper => !text,
        _ => true,
    };
    b.layers.iter().filter(ok).collect()
}
/// Width, height and rounding of the board. A shape that is not a rectangle keeps its size and may be rounded.
pub fn outline_size(ui: &mut Ui, s: &mut AppState, b: &Board) {
    let Some((lo, hi)) = board::outline_size(b) else {
        let usual = [50.0, 40.0].map(|v| Some(Nm::mm(v)));
        let mut size = local(|l| l.size).unwrap_or(usual);
        let [w, h] = &mut size;
        length_row(ui, "Width", w);
        length_row(ui, "Height", h);
        local(|l| l.size = Some(size));
        if let [Some(w), Some(h)] = size
            && forms::push_button(ui, "Set the outline", true)
            && s.run("board.outline", json!({"width": w, "height": h}))
                .is_some()
        {
            s.board.fitted = false;
        }
        return;
    };
    let known = board::outline_segs(b).and_then(|v| board::corners(&v));
    let square = known.as_ref().is_some_and(|(v, _)| {
        let level = |i: usize| v[i].x == v[(i + 1) % 4].x || v[i].y == v[(i + 1) % 4].y;
        v.len() == 4 && (0..4).all(level)
    });
    let (mut w, mut h) = (Some(hi.x - lo.x), Some(hi.y - lo.y));
    let mut radius = known.as_ref().map(|k| k.1);
    let mut ring = known.map(|k| k.0);
    let mut hit = false;
    if square {
        hit = length_row(ui, "Width", &mut w) | length_row(ui, "Height", &mut h);
        if let (Some(w), Some(h)) = (w, h) {
            let (x, y) = (lo.x + w, lo.y + h);
            ring = Some(vec![lo, Pt { x, y: lo.y }, Pt { x, y }, Pt { x: lo.x, y }]);
        }
    } else {
        forms::info_row(ui, "Width", &mm(hi.x - lo.x));
        forms::info_row(ui, "Height", &mm(hi.y - lo.y));
    }
    if let Some(ring) = ring {
        hit |= length_row(ui, "Corner radius", &mut radius);
        if hit {
            let r = radius.filter(|r| r.0 > 0).unwrap_or_default();
            let path = board::rounded(&ring, r);
            s.run("board.outline_path", json!({"path": path}));
        }
    }
}

fn pair(ui: &mut Ui, s: &mut AppState) {
    let p = s.session.project().clone();
    let pairs: Vec<_> = p
        .rules
        .values()
        .filter_map(|r| match &r.scope {
            Scope::Pair(a, b) => Some((r.name.as_str(), [a, b])),
            _ => None,
        })
        .collect();
    let mut names = vec!["Pick on the board"];
    names.extend(pairs.iter().map(|x| x.0));
    let was = pairs
        .iter()
        .position(|x| x.1.into_iter().eq(&s.board.nets))
        .map_or(0, |i| i + 1);
    let mut sel = was;
    if !pairs.is_empty() {
        forms::choice_row(ui, "Pair rule", &names, &mut sel);
    }
    for (i, label) in ["Net 1", "Net 2"].into_iter().enumerate() {
        let net = s.board.nets.get(i).map_or("—", net_label);
        forms::info_row(ui, label, net);
    }
    forms::info_row(ui, "Width, gap", "from the design rules");
    if sel != was {
        s.board.draft.clear();
        s.board.nets = match sel.checked_sub(1).and_then(|i| pairs.get(i)) {
            Some((_, nets)) => nets.map(Clone::clone).to_vec(),
            None => Vec::new(),
        };
    }
    if !s.board.nets.is_empty() && forms::push_button(ui, "Pick other nets", false) {
        s.board.nets.clear();
        s.board.draft.clear();
    }
}

fn tune_form(ui: &mut Ui, s: &AppState, o: &mut Options) -> Option<&'static str> {
    let Some(net) = super::selected_net(s) else {
        forms::info_row(ui, "Net", "none selected");
        return None;
    };
    let b = s.session.project().board.as_ref()?;
    forms::info_row(ui, "Net", net_label(&net));
    forms::info_row(
        ui,
        "Length now",
        &super::length(super::properties::net_length(b, &net)),
    );
    let mut v = Some(o.target).filter(|v| v.0 > 0);
    if length_row(ui, "Target", &mut v) {
        o.target = v.unwrap_or_default();
    }
    forms::push_button(ui, "Tune length", true).then_some("tune")
}
fn tune(s: &mut AppState) -> bool {
    let Some(net) = super::selected_net(s) else {
        s.notice = Some("Click a track or pad of the net first".into());
        return false;
    };
    let target = local(|l| l.tools.target);
    if target.0 <= 0 {
        s.notice = Some("The target length must be a positive number in mm".into());
        return false;
    }
    let Some(v) = s.run("route.tune", json!({"net": net, "length": target})) else {
        return false;
    };
    let base = s.session.project().clone();
    local(|l| l.tools.tuned = v["length"].as_i64().map(|n| (base, net, Nm(n))));
    true
}
#[cfg(test)]
pub fn tune_to(s: &mut AppState, net: &str, target: Nm) -> bool {
    s.board.selected = vec![Item::Net(NetName(net.into()))];
    local(|l| l.tools.target = target);
    tune(s)
}

pub fn open_popup(ctx: &egui::Context) {
    let at = ctx.input(|i| i.pointer.hover_pos());
    let middle = local(|l| l.canvas).map(|r| r.center());
    local(|l| {
        l.tools.popup = if l.tools.popup.is_some() {
            None
        } else {
            at.or(middle)
        }
    });
}
/// true: the list was open.
pub fn close_popup() -> bool {
    local(|l| l.tools.popup.take()).is_some()
}
/// Widths and layers next to the pointer, for the track being drawn.
pub fn popup(ctx: &egui::Context, s: &mut AppState) {
    const WIDTHS: [f64; 8] = [0.127, 0.15, 0.2, 0.25, 0.4, 0.5, 1.0, 2.0];
    let Some(at) = local(|l| l.tools.popup).filter(|_| s.board.tool == "track") else {
        return;
    };
    let p = s.session.project().clone();
    let Some(b) = &p.board else { return };
    let now = local(|l| l.tools.width);
    let mut close = false;
    let area = egui::Area::new(egui::Id::unique("pcb_track_popup"))
        .order(egui::Order::Foreground)
        .fixed_pos(at + egui::vec2(12.0, 12.0))
        .constrain(true)
        .show(ctx, |ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| {
                let quiet = Tokens::get(ui.ctx()).text_dim;
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.colored_label(quiet, "Width");
                        if ui
                            .selectable_label(now.is_none(), "From the rules")
                            .clicked()
                        {
                            local(|l| l.tools.width = None);
                            close = true;
                        }
                        for w in WIDTHS.map(Nm::mm) {
                            if ui.selectable_label(now == Some(w), mm(w)).clicked() {
                                local(|l| l.tools.width = Some(w));
                                close = true;
                            }
                        }
                    });
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.colored_label(quiet, "Layer");
                        for l in copper_layers(b) {
                            let on = l.id == s.board.active;
                            if ui.selectable_label(on, &l.name).clicked() && !on {
                                // Copper does not change its layer in mid-track without a via.
                                s.board.active = l.id;
                                s.board.draft.clear();
                                close = true;
                            }
                        }
                        if !s.board.draft.is_empty() {
                            ui.colored_label(quiet, "V changes it with a via");
                        }
                    });
                });
            });
        });
    if close || area.response.clicked_elsewhere() {
        close_popup();
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::hand::Hand;
    use super::*;
    use cc_engine::Session;
    use egui::Key;
    fn board_of(s: &AppState) -> &Board {
        s.session.project().board.as_ref().unwrap()
    }
    /// One track of net A with a branch in the middle, on an empty board.
    fn tee() -> AppState {
        let mut p = samples::divider();
        let b = p.board.as_mut().unwrap();
        (b.footprints, b.tracks, b.vias) = Default::default();
        let mut s = AppState::new(Session::new(p));
        for (l, a, z) in [
            (F_CU, (5.0, 5.0), (25.0, 5.0)),
            (B_CU, (15.0, 5.0), (15.0, 15.0)),
        ] {
            let path = [Pt::mm(a.0, a.1), Pt::mm(z.0, z.1)];
            s.run(
                "route.track",
                json!({"layer": l, "net": "A", "path": path, "width": 200_000}),
            )
            .unwrap();
        }
        s
    }
    #[test]
    fn a_via_splits_the_track_it_is_set_on() {
        let mut s = tee();
        s.run("route.via", json!({"at": Pt::mm(15.0, 5.0), "net": "A"}))
            .unwrap();
        let b = board_of(&s);
        // The back track ends there already.
        assert_eq!((b.tracks.len(), cc_net::ratsnest(b).len()), (3, 0));
        let ends =
            |t: &Track| matches!(t.seg, Seg::Line { a, b } if [a, b].contains(&Pt::mm(15.0, 5.0)));
        assert!(b.tracks.values().all(ends));
        // Another net and a locked track stay whole.
        s.run("route.via", json!({"at": Pt::mm(10.0, 5.0), "net": "B"}))
            .unwrap();
        assert_eq!(board_of(&s).tracks.len(), 3);
    }
    #[test]
    fn a_drag_that_cuts_is_refused_in_words() {
        let mut s = tee();
        s.run("route.via", json!({"at": Pt::mm(15.0, 5.0), "net": "A"}))
            .unwrap();
        let before = s.session.project().clone();
        let id = *board_of(&s).vias.keys().next().unwrap();
        s.notice = None;
        // Only the via, without its tracks.
        let q = Slide {
            via: Some((id, Pt::mm(0.0, 4.0))),
            ..Default::default()
        };
        apply(&mut s, Event::Slide(q));
        assert!(s.notice.as_ref().unwrap().contains("connection of net A"));
        assert!(Arc::ptr_eq(&before, s.session.project()));
    }
    #[test]
    fn random_drags_by_hand_keep_every_connection() {
        let mut seed = 5u64;
        let mut r = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let mut h = Hand::pcb(AppState::new(Session::new(samples::divider())));
        h.settle();
        h.s.run("route.auto", json!({})).unwrap();
        for at in [Pt::mm(8.0, 6.0), Pt::mm(20.0, 12.0)] {
            // A via on the middle of whatever track is the nearest.
            let far = |t: &Track| match t.seg {
                Seg::Line { a, b } => cc_geom::dist_pt_seg(at, a, b),
                Seg::Arc { .. } => f64::MAX,
            };
            let t = h
                .board()
                .tracks
                .values()
                .min_by(|x, y| far(x).total_cmp(&far(y)));
            let t = t.unwrap().clone();
            let Seg::Line { a, b } = t.seg else { continue };
            let mid = Pt::new((a.x.0 + b.x.0) / 2, (a.y.0 + b.y.0) / 2);
            h.s.run("route.via", json!({"at": mid, "net": t.net}))
                .unwrap();
        }
        h.settle();
        let (mut moved, mut said) = (0, 0);
        for i in 0..300 {
            h.s.prefs.push = i % 2 == 0;
            let b = h.board().clone();
            let open = cc_net::ratsnest(&b).len();
            let tracks: Vec<_> = b.tracks.values().collect();
            let from = if r(4) == 0 {
                b.vias
                    .values()
                    .nth(r(b.vias.len() as u64) as usize)
                    .unwrap()
                    .at
            } else {
                let Seg::Line { a, b } = tracks[r(tracks.len() as u64) as usize].seg else {
                    continue;
                };
                Pt::new((a.x.0 + b.x.0) / 2, (a.y.0 + b.y.0) / 2)
            };
            let (x, y) = (from.x.to_mm(), from.y.to_mm());
            let by = |v: u64| (v as f64 - 10.0) / 4.0;
            let to = (x + by(r(21)), y + by(r(21)));
            h.key(Key::Escape);
            (h.s.board.selected, h.s.notice) = Default::default();
            h.said.clear();
            h.drag((x, y), to);
            if h.board().footprints != b.footprints {
                // The pointer was on a part.
                h.s.run("edit.undo", json!({})).unwrap();
                continue;
            }
            let now = h.board();
            let same = now.tracks == b.tracks && now.vias == b.vias;
            assert!(cc_net::ratsnest(now).len() <= open, "drag {i}: {}", h.said);
            moved += usize::from(!same);
            if same && !h.said.is_empty() {
                said += 1;
                println!("{}", h.said);
            }
        }
        println!("{moved} moved, {said} refused in words");
        assert!(moved > 100, "{moved} moved, {said} refused");
    }
}
