//! The assistant's pointer: before one of its changes is made, a second pointer goes to the place and presses there,
//! so that the user can follow the work.
use crate::chat::label;
use crate::state::{AppState, Workspace};
use cc_look::{Tokens, fonts};
use cc_mcp::bridge::Request;
use cc_model::{Project, Pt, SheetId};
use egui::{Color32, Context, Pos2, Rect, Shape, Stroke, pos2, vec2};
use serde_json::Value;
use std::collections::VecDeque;

/// Choices in the preferences: what they are called and how fast the pointer is.
pub const SPEEDS: [(&str, f64); 4] = [
    ("Hidden", 0.0),
    ("Slow", 0.5),
    ("Normal", 1.0),
    ("Fast", 2.5),
];
/// Seconds to reach a place and to press there, and the most that one request may take.
const GLIDE: f64 = 0.45;
const PRESS: f64 = 0.2;
const LONGEST: f64 = 1.8;
/// Places it visits for one command and for one request.
const PLACES: usize = 3;
const STOPS: usize = 6;
/// Seconds it stays after the last change, and its fading.
const REST: f64 = 4.0;
const FADE: f64 = 0.4;
/// Frames to wait for a place that is not on the screen.
const PATIENCE: u32 = 20;

#[derive(Clone, Debug, PartialEq)]
enum Spot {
    /// A button of a workspace.
    Button(Workspace, String),
    Sheet(SheetId, Pt),
    Board(Pt),
}
struct Job {
    request: Request,
    stops: VecDeque<(String, Spot)>,
    /// How much faster than usual, so that many stops do not take long.
    speed: f64,
    from: Pos2,
    began: f64,
    pressed: bool,
    lost: u32,
}
#[derive(Default)]
pub struct Pointer {
    /// The canvas of the sheet and of the board, if it was drawn in this frame.
    pub canvas: [Option<Rect>; 2],
    /// The user went elsewhere during this answer, so the view stays with the user.
    pub away: bool,
    at: Option<Pos2>,
    /// What it rests on: it stays there when the view moves.
    on: Option<Spot>,
    label: String,
    job: Option<Job>,
    presses: Vec<(Pos2, f64)>,
    /// When it last did something.
    acted: f64,
}
impl Pointer {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    #[cfg(test)]
    pub fn presses_for(&self, label: &str) -> bool {
        self.label == label && self.job.as_ref().is_some_and(|j| j.pressed)
    }
    /// The request it was about to carry out.
    pub fn stop(&mut self) -> Option<Request> {
        self.job.take().map(|j| j.request)
    }
}
/// At most `n` of them, with the first and the last.
fn some<T: Clone>(all: &[T], n: usize) -> Vec<T> {
    if all.len() <= n || n < 2 {
        return all.iter().take(n).cloned().collect();
    }
    let at = |i| all.get(i * (all.len() - 1) / (n - 1)).cloned();
    (0..n).filter_map(at).collect()
}
/// Every point, and every word that could name a part.
fn walk<'a>(v: &'a Value, points: &mut Vec<Pt>, words: &mut Vec<&'a str>) {
    match v {
        Value::Object(m) => {
            if let (Some(x), Some(y)) = (v["x"].as_i64(), v["y"].as_i64()) {
                points.push(Pt::new(x, y));
                return;
            }
            let texts = ["name", "net", "net_name", "text", "value", "part", "sheet"];
            for (k, v) in m {
                if !texts.contains(&k.as_str()) {
                    walk(v, points, words);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|v| walk(v, points, words)),
        // "R1.2" is a pin of R1.
        Value::String(s) => words.push(s.split('.').next().unwrap_or(s)),
        _ => {}
    }
}
/// Where a command works.
fn spots(p: &Project, id: &str, params: &Value) -> Vec<Spot> {
    let (mut points, mut words) = (Vec::new(), Vec::new());
    walk(params, &mut points, &mut words);
    let named = |id: String, name: &str| words.iter().any(|w| *w == name || *w == id);
    let group = id.split('.').next().unwrap_or_default();
    let mut out: Vec<Spot> = match group {
        "schematic" => {
            let asked = params["sheet"].as_str();
            let asked = asked.and_then(|a| {
                let found = p
                    .sheets
                    .iter()
                    .find(|(k, s)| s.name == a || String::from(**k) == a);
                found.map(|x| *x.0)
            });
            let sheet = asked.unwrap_or(p.root);
            let parts = p.sheets.iter().flat_map(|(k, s)| {
                let found = s
                    .symbols
                    .iter()
                    .filter(|(i, y)| named((**i).into(), &y.designator));
                found.map(|(_, y)| Spot::Sheet(*k, y.at))
            });
            parts
                .chain(points.iter().map(|q| Spot::Sheet(sheet, *q)))
                .collect()
        }
        "board" | "route" | "zone" | "pour" | "channel" | "panel" => {
            let all = p.board.iter().flat_map(|b| &b.footprints);
            let parts = all.filter(|(i, f)| named((**i).into(), &f.designator));
            let parts = parts.map(|(_, f)| Spot::Board(f.at));
            parts
                .chain(points.iter().map(|q| Spot::Board(*q)))
                .collect()
        }
        _ => Vec::new(),
    };
    if out.is_empty() {
        let button = match group {
            "schematic" => Workspace::Schematic,
            "board" | "route" | "pour" | "zone" | "drc" | "export" | "fab" => Workspace::Pcb,
            "sim" => Workspace::Simulate,
            _ => return out,
        };
        let id = if group == "sim" { "sim.run" } else { id };
        out.push(Spot::Button(button, id.into()));
    }
    some(&out, PLACES)
}
/// Where it is on the screen now.
fn place(ctx: &Context, s: &AppState, spot: &Spot) -> Option<Pos2> {
    let [sheet, board] = s.pointer.canvas;
    let (canvas, at) = match spot {
        Spot::Button(_, id) => return cc_ui::shell::button_at(ctx, id).map(|r| r.center()),
        Spot::Sheet(id, q) if *id == s.schematic.sheet => {
            (sheet?, s.schematic.view.to_screen(sheet?, *q))
        }
        Spot::Sheet(..) => return None,
        Spot::Board(q) => (board?, s.board.view.to_screen(board?, *q)),
    };
    canvas.shrink(8.0).contains(at).then_some(at)
}
/// Steps back until the place and what is drawn are both in view. A large drawing would become too small to read, so
/// there the view only moves.
fn widen(view: &mut cc_canvas::View, canvas: Rect, all: impl Iterator<Item = Pt>, to: Pt) {
    let (a, b) = all.fold((to, to), |(a, b), q| {
        (
            Pt::new(a.x.0.min(q.x.0), a.y.0.min(q.y.0)),
            Pt::new(b.x.0.max(q.x.0), b.y.0.max(q.y.0)),
        )
    });
    let before = view.scale;
    view.fit(canvas, a, b);
    view.scale = view.scale.min(before);
    if view.scale < before / 4.0 {
        view.scale = before;
        view.center = (to.x.0 as f64, to.y.0 as f64);
    }
}
/// Brings the place into view, unless the user works on something else.
fn follow(s: &mut AppState, spot: &Spot) {
    let hand = s.schematic.dragging()
        || s.board.dragging()
        || !s.schematic.draft.is_empty()
        || !s.board.draft.is_empty();
    if s.pointer.away || !s.prefs.follow_agent || hand {
        return;
    }
    let [sheet, board] = s.pointer.canvas;
    match spot {
        Spot::Button(w, _) if *w != s.here => s.go = Some(*w),
        Spot::Button(..) => {}
        Spot::Sheet(id, _) if *id != s.schematic.sheet => {
            crate::schematic::go_to(s, *id);
            s.go = Some(Workspace::Schematic);
        }
        Spot::Sheet(id, q)
            if let Some(canvas) = sheet
                && s.schematic.fitted =>
        {
            let p = s.session.project();
            let all = p
                .sheets
                .get(id)
                .into_iter()
                .flat_map(|x| x.symbols.values());
            let all = all.map(|y| y.at);
            widen(&mut s.schematic.view, canvas, all, *q);
        }
        Spot::Sheet(..) => s.go = Some(Workspace::Schematic),
        Spot::Board(q)
            if let Some(canvas) = board
                && s.board.fitted =>
        {
            let b = s.session.project().board.as_ref();
            let all = b
                .into_iter()
                .flat_map(|b| b.footprints.values())
                .map(|f| f.at);
            widen(&mut s.board.view, canvas, all, *q);
        }
        Spot::Board(_) => s.go = Some(Workspace::Pcb),
    }
}
/// Takes a request to act out. It comes back at once if there is nothing to show.
pub fn start(ctx: &Context, s: &mut AppState, request: Request) -> Option<Request> {
    let speed = SPEEDS.get(s.prefs.pointer).map_or(1.0, |x| x.1);
    let project = s.session.project().clone();
    let changes = request.commands.iter().filter(|(id, p)| {
        id.starts_with("sim.")
            || cc_engine::effect(id, p).is_some_and(|e| e != cc_engine::Effect::Read)
    });
    let mut stops: Vec<(String, Spot)> = Vec::new();
    for (id, params) in changes {
        for spot in spots(&project, id, params) {
            if stops.last().is_none_or(|x| x.1 != spot) {
                stops.push((label(id).to_owned(), spot));
            }
        }
    }
    if let Some(x) = stops.last() {
        s.pointer.label.clone_from(&x.0);
    }
    s.pointer.acted = ctx.input(|i| i.time);
    let drawn = s.pointer.canvas.iter().any(Option::is_some);
    if speed == 0.0 || s.prefs.still || stops.is_empty() || !(drawn || s.prefs.follow_agent) {
        return Some(request);
    }
    let stops = some(&stops, STOPS);
    let whole = stops.len() as f64 * (GLIDE + PRESS) / speed;
    let middle = ctx.content_rect().center();
    s.pointer.job = Some(Job {
        request,
        stops: stops.into(),
        speed: speed * (whole / LONGEST).max(1.0),
        from: s.pointer.at.unwrap_or(middle),
        began: s.pointer.acted,
        pressed: false,
        lost: 0,
    });
    ctx.request_repaint();
    None
}
/// Moves it along, once per frame. Returns the request when it has been acted out.
pub fn step(ctx: &Context, s: &mut AppState) -> Option<Request> {
    let now = ctx.input(|i| i.time);
    s.pointer.presses.retain(|p| now - p.1 < 0.6);
    let Some(mut job) = s.pointer.job.take() else {
        if let Some(at) = s.pointer.on.clone().and_then(|on| place(ctx, s, &on)) {
            s.pointer.at = Some(at);
        }
        return None;
    };
    ctx.request_repaint();
    s.pointer.acted = now;
    let Some((name, spot)) = job.stops.front().cloned() else {
        // The user may have started something meanwhile.
        if s.work.is_none() {
            return Some(job.request);
        }
        s.pointer.job = Some(job);
        return None;
    };
    s.pointer.label = name;
    let Some(to) = place(ctx, s, &spot) else {
        follow(s, &spot);
        job.lost += 1;
        job.began = now;
        if job.lost > PATIENCE {
            job.stops.clear();
        }
        s.pointer.job = Some(job);
        return None;
    };
    let gone = (now - job.began) * job.speed;
    if job.pressed {
        s.pointer.at = Some(to);
        if gone >= PRESS {
            job.stops.pop_front();
            (job.from, job.began, job.pressed, job.lost) = (to, now, false, 0);
        }
    } else {
        let t = (gone / GLIDE).clamp(0.0, 1.0) as f32;
        s.pointer.at = Some(job.from + (to - job.from) * (t * t * (3.0 - 2.0 * t)));
        s.pointer.on = Some(spot);
        if t >= 1.0 {
            (job.pressed, job.began) = (true, now);
            s.pointer.presses.push((to, now));
        }
    }
    s.pointer.job = Some(job);
    None
}
/// Draws it over everything, with the name of the assistant and what it does.
pub fn paint(ctx: &Context, s: &AppState) {
    let (p, now) = (&s.pointer, ctx.input(|i| i.time));
    let Some(at) = p.at.filter(|_| s.prefs.pointer != 0) else {
        return;
    };
    let left = if s.chat.working() {
        1.0
    } else {
        1.0 - (now - p.acted - REST) / FADE
    };
    if left <= 0.0 {
        return;
    }
    if !s.chat.working() || !p.presses.is_empty() {
        ctx.request_repaint();
    }
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("cc_agent_pointer"));
    let mut painter = ctx.layer_painter(layer);
    painter.set_opacity(left.min(1.0) as f32);
    let (ink, white) = (Tokens::get(ctx).agent, Color32::WHITE);
    for (at, since) in &p.presses {
        let k = ((now - since) / 0.6).clamp(0.0, 1.0) as f32;
        let edge = Stroke::new(2.5 * (1.0 - k) + 0.5, ink.gamma_multiply(1.0 - k));
        painter.circle_stroke(*at, 5.0 + 22.0 * k, edge);
    }
    let corner = |x: f32, y: f32| at + vec2(x, y);
    let (tip, low, notch, side) = (
        corner(0.0, 0.0),
        corner(4.5, 17.0),
        corner(8.0, 9.5),
        corner(16.5, 7.0),
    );
    for half in [vec![tip, low, notch], vec![tip, notch, side]] {
        painter.add(Shape::convex_polygon(half, ink, Stroke::NONE));
    }
    painter.add(Shape::closed_line(
        vec![tip, low, notch, side],
        Stroke::new(1.5, white),
    ));
    let busy = p.job.is_some() || s.work.is_some();
    let text = match p.label.as_str() {
        label if busy && !label.is_empty() => format!("{} · {label}", s.chat.name()),
        _ => s.chat.name().to_owned(),
    };
    let font = fonts::medium(ctx, Tokens::SMALL);
    let text = painter.layout_no_wrap(text, font, white);
    let size = text.size() + vec2(14.0, 6.0);
    let room = ctx.content_rect().shrink(4.0);
    let x = (at.x + 13.0).min(room.right() - size.x);
    let y = if at.y + 18.0 + size.y > room.bottom() {
        at.y - size.y - 6.0
    } else {
        at.y + 18.0
    };
    let tag = Rect::from_min_size(pos2(x, y), size);
    painter.rect_filled(tag, Tokens::RADIUS, ink);
    painter.galley(tag.min + vec2(7.0, 3.0), text, white);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn finds_the_places_of_a_command() {
        let p = cc_model::samples::divider();
        let y = p.sheets[&p.root]
            .symbols
            .values()
            .find(|y| y.designator == "R1")
            .unwrap();
        let on = |id: &str, v: Value| spots(&p, id, &v);
        let r1 = Spot::Sheet(p.root, y.at);
        assert_eq!(
            on("schematic.net", json!({"name": "R2", "pins": ["R1.1"]})),
            [r1]
        );
        let at = json!({"at": {"x": 5, "y": 7}, "part": "R"});
        assert_eq!(
            on("schematic.place", at),
            [Spot::Sheet(p.root, Pt::new(5, 7))]
        );
        let path: Vec<Value> = (0..50).map(|i| json!({"x": i, "y": 0})).collect();
        let path = on("route.track", json!({"path": path}));
        assert_eq!(path.len(), PLACES);
        assert_eq!(
            (&path[0], &path[2]),
            (&Spot::Board(Pt::new(0, 0)), &Spot::Board(Pt::new(49, 0)))
        );
        let run = Spot::Button(Workspace::Simulate, "sim.run".into());
        assert_eq!(on("sim.run", json!({})), [run]);
        assert!(on("project.save", json!({})).is_empty());
    }
}
