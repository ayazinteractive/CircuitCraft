//! The PCB workspace: toolbar, keys, docks and status bar around the board canvas.
mod check;
mod exact;
mod integrity;
mod left;
mod nets;
pub(crate) mod output;
mod parts;
mod probe;
mod properties;
mod refill;
mod rules;
mod stackup;
#[cfg(test)]
pub(crate) mod tests;
mod tools;
use crate::state::{AppState, Done};
use cc_canvas::board::{self, layer_color};
use cc_canvas::net_label;
use cc_look::tokens::{EdaTokens, Tokens};
use cc_model::*;
use cc_ui::shell::{Button, Section, Status, Tab, Tone};
use cc_ui::{dock, forms, shell};
use egui::{Color32, Key, Modifiers, Rect};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A window over the workspace.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Window {
    Rules,
    Stackup,
    Output,
    /// Move by numbers.
    Move,
    Array,
}
type NetRows = (Arc<Project>, String, (Vec<NetName>, Vec<Vec<String>>));
/// Temporary state of this view only; the UI runs on a single thread.
#[derive(Default)]
struct Local {
    check: check::Check,
    /// The project whose DRC the user asked for; its result is announced.
    announce: Option<Arc<Project>>,
    /// Why the last check gave no result.
    failed: Option<String>,
    nets: BTreeSet<NetName>,
    /// Missing connections per net.
    open: BTreeMap<NetName, usize>,
    ground: Option<NetName>,
    window: Option<Window>,
    left: left::Left,
    tools: tools::Options,
    rule: Option<rules::Draft>,
    stack: Option<stackup::Draft>,
    output: output::Form,
    /// The export waiting for overwrite confirmation, and when that expires.
    confirm: Option<(String, std::time::Instant)>,
    /// Where the canvas was drawn last.
    canvas: Option<Rect>,
    /// The size typed for a board without an outline.
    size: Option<[Option<Nm>; 2]>,
    /// Undo steps before the drag that is going on.
    drag: Option<usize>,
    refill: refill::Refill,
    probe: probe::Probe,
    parts: parts::Parts,
    exact: exact::Form,
    integrity: integrity::Form,
    /// The lines of the net table, and the project and filter they were made for.
    net_rows: Option<NetRows>,
    /// When the results of the last check stopped describing the board.
    since: Option<f64>,
    checked: bool,
    /// The last place of the pointer on the board.
    at: Pt,
}
thread_local! {
    static LOCAL: RefCell<Local> = RefCell::default();
}
fn local<R>(f: impl FnOnce(&mut Local) -> R) -> R {
    LOCAL.with(|l| f(&mut l.borrow_mut()))
}

pub fn tabs(s: &AppState) -> Vec<Tab> {
    let ready = s.session.project().board.is_some();
    let sel = &s.board.selected;
    let parts = !footprints(s).is_empty();
    let several = sel.len() > 1;
    let routing = s.work.is_some();
    let b = |id: &str, label: &str, icon: &str, enabled: bool| Button {
        id: id.into(),
        label: label.into(),
        icon: icon.into(),
        enabled: enabled && ready,
        active: tool_of(id) == Some(s.board.tool.as_str()),
    };
    let sec = |title: &str, buttons: Vec<Button>| Section {
        title: title.into(),
        buttons,
    };
    let tab = |title: &str, sections: Vec<Section>| Tab {
        title: title.into(),
        sections,
    };
    let board = s.session.project().board.as_ref();
    let routed = board.is_some_and(|b| !b.tracks.is_empty());
    let filled = s.session.project().board.as_ref();
    let filled = filled.is_some_and(|b| !b.footprints.is_empty());
    let zones = s
        .session
        .project()
        .board
        .iter()
        .flat_map(|b| b.zones.values());
    let teardrops = Button {
        active: zones.into_iter().any(board::is_teardrop),
        ..b("route.teardrops", "Teardrops", "teardrop", true)
    };
    vec![
        tab(
            "Layout",
            vec![
                sec(
                    "Pointer",
                    vec![
                        b("tool.select", "Select", "select", true),
                        b("tool.measure", "Measure", "rule", true),
                    ],
                ),
                sec(
                    "Edit",
                    vec![
                        b("board.rotate", "Rotate", "rotate", parts),
                        b("board.flip", "Flip to the other side", "flip", parts),
                        b("lock", "Lock or unlock", "lock", !sel.is_empty()),
                        b("edit.delete", "Delete", "delete", !sel.is_empty()),
                    ],
                ),
                sec(
                    "Place",
                    vec![
                        b("tool.place", "Place parts one by one", "component", true),
                        b("board.arrange", "Arrange beside the board", "arrange", true),
                        b(
                            "board.place",
                            "Place automatically: a starting point",
                            "auto_place",
                            parts::busy().is_none() && !routing,
                        ),
                    ],
                ),
                sec(
                    "Align",
                    vec![
                        b("align.left", "Align left", "align_left", several),
                        b("align.right", "Align right", "align_right", several),
                        b("align.top", "Align top", "align_top", several),
                        b("align.bottom", "Align bottom", "align_bottom", several),
                        b(
                            "window.array",
                            "Array in a grid or circle",
                            "grid",
                            !sel.is_empty(),
                        ),
                    ],
                ),
                sec(
                    "Draw",
                    vec![
                        b("tool.outline", "Board outline", "outline", true),
                        b("tool.cutout", "Cut-out in the board", "polygon", true),
                        b("tool.line", "Line", "line", true),
                        b("tool.rect", "Rectangle", "rectangle", true),
                        b("tool.circle", "Circle", "circle", true),
                        b("tool.text", "Text", "text", true),
                        b("tool.hole", "Mounting hole", "hole", true),
                        b("tool.dimension", "Dimension", "distribute_x", true),
                    ],
                ),
            ],
        ),
        tab(
            "Route",
            vec![
                sec(
                    "Interactive",
                    vec![
                        b("tool.select", "Select", "select", true),
                        b("route.track", "Route track", "track", true),
                        b("tool.pair", "Route differential pair", "pair", true),
                        b("tool.tune", "Tune length", "tune", true),
                        b("route.via", "Via", "via", true),
                    ],
                ),
                sec(
                    "Copper",
                    vec![
                        b("tool.zone", "Copper zone", "pour", true),
                        b("tool.keepout", "Keepout", "keepout", true),
                        b("tool.stitch", "Stitch zones with vias", "stitch", true),
                        teardrops,
                        b("pour.fill", "Fill zones", "fill", true),
                    ],
                ),
                sec(
                    "Remove",
                    vec![b(
                        "route.unroute",
                        "Remove unlocked tracks and vias",
                        "unroute",
                        !routing,
                    )],
                ),
                // The labelled button of the toolbar.
                sec(
                    "Auto",
                    vec![b(
                        "route.auto",
                        "Autoroute",
                        "autoroute",
                        !routing && filled,
                    )],
                ),
                sec(
                    "Improve",
                    vec![b(
                        "route.improve",
                        "Improve finished tracks: fewer vias, shorter ways",
                        "arrange",
                        !routing && routed,
                    )],
                ),
            ],
        ),
        tab(
            "Check",
            vec![
                sec(
                    "Check",
                    vec![b("drc.run", "Check design rules", "drc", true)],
                ),
                sec(
                    "Setup",
                    vec![
                        b(
                            "window.rules",
                            "Design rules and net classes",
                            "netlist",
                            true,
                        ),
                        b("tool.area", "Rule for an area", "polygon", true),
                        b("window.stackup", "Layer stack", "stackup", true),
                    ],
                ),
                sec(
                    "Integrity",
                    vec![Button {
                        active: integrity::is_open(),
                        ..b(
                            "window.integrity",
                            "Power and signal integrity",
                            "impedance",
                            true,
                        )
                    }],
                ),
            ],
        ),
        tab(
            "Output",
            vec![sec(
                "Files",
                vec![
                    b("window.output", "Export for manufacturing", "export", true),
                    b("export.gerber", "Export Gerber only", "gerber", true),
                    b("export.bom", "Export parts list only", "bom", true),
                    b("export.kicad_pcb", "Export KiCad PCB only", "kicad", true),
                    b("export.pdf", "Export PDF only", "pdf", true),
                ],
            )],
        ),
    ]
}

/// The tool a button starts. Where a command does the same it has that command's id, which gives it a shortcut.
fn tool_of(id: &str) -> Option<&str> {
    match id {
        "route.track" => Some("track"),
        "route.via" => Some("via"),
        _ => id.strip_prefix("tool."),
    }
}
/// The selected parts, in the order they were selected.
fn footprints(s: &AppState) -> Vec<FootprintId> {
    let mut out = Vec::new();
    for i in &s.board.selected {
        if let Item::Footprint(id) | Item::Pad(id, _) = i
            && !out.contains(id)
        {
            out.push(*id);
        }
    }
    out
}
/// What the edit commands accept: everything but nets.
fn items(s: &AppState) -> Vec<Item> {
    let list = s.board.selected.iter();
    list.filter(|i| !matches!(i, Item::Net(_) | Item::Pad(..)))
        .cloned()
        .collect()
}
fn is_locked(b: &Board, i: &Item) -> Option<bool> {
    Some(match i {
        Item::Footprint(id) => b.footprints.get(id)?.locked,
        Item::Track(id) => b.tracks.get(id)?.locked,
        Item::Via(id) => b.vias.get(id)?.locked,
        _ => return None,
    })
}
fn copper_layers(b: &Board) -> impl Iterator<Item = &Layer> {
    b.layers.iter().filter(|l| l.kind == LayerKind::Copper)
}
/// The zones wait for a refill.
fn stale(b: &Board) -> bool {
    b.zones
        .values()
        .any(|z| !z.keepout && z.filled_at.is_none())
}

/// Call every frame, whatever workspace is shown: every edit ends with fresh copper.
pub fn poll(ctx: &egui::Context, s: &mut AppState) {
    let mut job = local(|l| std::mem::take(&mut l.refill));
    s.board.pouring = job.poll(s);
    local(|l| l.refill = job);
    if s.board.pouring {
        ctx.request_repaint_after(std::time::Duration::from_millis(15));
    }
}
/// Handles a toolbar button or a menu entry. true = handled.
pub fn action(s: &mut AppState, id: &str) -> bool {
    if id == "tool.place" {
        parts::pick_up(s, None);
        return true;
    }
    if let Some(how) = id.strip_prefix("similar.") {
        parts::similar(s, how);
        return true;
    }
    if let Some(tool) = tool_of(id) {
        return tools::start(s, tool);
    }
    if let Some(how) = id.strip_prefix("align.") {
        s.run("edit.align", json!({"items": items(s), "how": how}));
        return true;
    }
    match id {
        "rotate" | "board.rotate" => rotate(s),
        "flip" | "board.flip" => {
            let each = |f| ("board.flip".to_string(), json!({"id": f}));
            let cmds: Vec<_> = footprints(s).into_iter().map(each).collect();
            if let Some(v) = run_all(s, &cmds) {
                v.iter().for_each(|v| parts::tell(s, v));
            }
        }
        "board.place" => parts::place(s),
        "board.arrange" => {
            let mut q = json!({});
            let picked: Vec<_> = footprints(s).into_iter().map(Item::Footprint).collect();
            if !picked.is_empty() {
                q["items"] = json!(picked);
            }
            if let Some(v) = s.run(id, q) {
                s.notice = Some(match v["arranged"].as_u64() {
                    Some(0) => "Every part is on the board already".into(),
                    n => format!(
                        "{} arranged beside the board",
                        cc_look::text::count(n.unwrap_or(0) as usize, "part")
                    ),
                });
                s.board.fitted = false;
            }
        }
        "delete" | "edit.delete" => {
            let list = items(s);
            if !list.is_empty() && s.run("edit.delete", json!({"items": list})).is_some() {
                s.board.selected.clear();
            }
        }
        "lock" => {
            let p = s.session.project().clone();
            let Some(b) = &p.board else { return true };
            let list: Vec<_> = items(s)
                .into_iter()
                .filter_map(|i| Some((is_locked(b, &i)?, i)))
                .collect();
            if list.is_empty() {
                s.notice = Some("Only parts, tracks and vias can be locked".into());
                return true;
            }
            let locked = !list.iter().all(|x| x.0);
            let list: Vec<_> = list.into_iter().map(|x| x.1).collect();
            s.run("edit.lock", json!({"items": list, "locked": locked}));
        }
        "select.all" => {
            if let Some(b) = &s.session.project().board {
                s.board.selected = board::items_in(b, &s.board, None, false);
            }
        }
        "select.net" => {
            if let Some(n) = selected_net(s) {
                s.board.selected = vec![Item::Net(n)];
            }
        }
        "select.connected" | "delete.connection" => {
            let copper = |i: &Item| matches!(i, Item::Track(_) | Item::Via(_));
            let list: Vec<_> = items(s).into_iter().filter(copper).collect();
            let q = json!({"items": list, "through_pads": id == "select.connected"});
            let Some(v) = s.run("route.connected", q) else {
                return true;
            };
            select_new(s, &v);
            if id == "delete.connection" {
                return action(s, "delete");
            }
        }
        "duplicate" | "edit.duplicate" => {
            let by = Pt::mm(2.0, 2.0);
            if let Some(v) = s.run("edit.duplicate", json!({"items": items(s), "by": by})) {
                select_new(s, &v);
            }
        }
        "show.schematic" => properties::show_in_schematic(s),
        "board.outline" => return tools::start(s, "outline"),
        "window.rules" => open(Window::Rules),
        "window.stackup" => open(Window::Stackup),
        "window.integrity" => integrity::toggle(),
        "window.output" => open(Window::Output),
        "window.move" | "window.array" if s.board.selected.is_empty() => {
            s.notice = Some("Select something on the board first".into());
        }
        "window.move" => open(Window::Move),
        "window.array" => exact::open_array(s),
        "board.swap" | "board.snap" => {
            let list: Vec<_> = footprints(s).into_iter().map(Item::Footprint).collect();
            let mut q = json!({"items": list});
            if id == "board.snap" {
                q["grid"] = json!(grid(s));
            }
            if let Some(v) = s.run(id, q) {
                parts::tell(s, &v);
            }
        }
        "route.auto" | "route.improve" | "route.rip" => {
            let q = match id {
                "route.improve" => json!({"improve": true}),
                "route.rip" => json!({"rip": true}),
                _ => json!({}),
            };
            let cmds = vec![("route.auto".to_string(), q)];
            s.start("Routing…", cmds, false, Default::default(), Done::Route);
        }
        "route.unroute" | "pour.fill" => {
            s.run(id, json!({}));
        }
        "route.teardrops" => {
            let b = s.session.project().board.as_ref();
            let on = b.is_some_and(|b| b.zones.values().any(board::is_teardrop));
            s.batch(&[
                (id.into(), json!({"enable": !on})),
                ("pour.fill".into(), json!({})),
            ]);
        }
        "pour.create" => {
            let net = ground(s);
            s.run(id, json!({"net": net, "layer": B_CU}));
        }
        "drc.run" => {
            if s.session.project().board.is_none() {
                s.notice = Some("There is no board to check yet".into());
                return true;
            }
            local(|l| {
                l.check.restart();
                l.announce = Some(s.session.project().clone());
            });
            left::open(s, left::Shown::Checks);
        }
        "export.gerber" | "export.bom" | "export.kicad_pcb" | "export.pdf" | "export.ipc2581"
        | "export.odb" | "export.ipc356" => match output::export(s, id) {
            Ok(text) if text.contains("not ready") => s.warn(text),
            Ok(text) => s.notice = Some(text),
            Err(e) => s.fail(format!("Export failed: {e}")),
        },
        _ => return false,
    }
    true
}
fn open(w: Window) {
    local(|l| l.window = Some(w));
}
/// The ground net, for new zones. Without a current report the nets are extracted here, once per click.
fn ground(s: &AppState) -> NetName {
    let p = s.session.project();
    local(|l| l.check.is_current(p).then(|| l.ground.clone()))
        .unwrap_or_else(|| check::ground(p))
        .unwrap_or_else(|| NetName("GND".into()))
}
fn selected_net(s: &AppState) -> Option<NetName> {
    let b = s.session.project().board.as_ref()?;
    s.board.selected.iter().find_map(|i| match i {
        Item::Net(n) => Some(n.clone()),
        Item::Track(id) => b.tracks.get(id)?.net.clone(),
        Item::Via(id) => b.vias.get(id)?.net.clone(),
        Item::Zone(id) => b.zones.get(id)?.net.clone(),
        _ => None,
    })
}
/// Selects what a paste or duplicate made.
fn select_new(s: &mut AppState, v: &Value) {
    match serde_json::from_value(v["items"].clone()) {
        Ok(items) => s.board.selected = items,
        Err(e) => s.fail(format!("The new items could not be selected: {e}")),
    }
}
/// A group turns around its middle, a single part around its own origin.
fn rotate(s: &mut AppState) {
    let list: Vec<_> = footprints(s).into_iter().map(Item::Footprint).collect();
    if !list.is_empty() {
        parts::shift(s, &list, Pt::default(), 1);
    }
}
/// One step. An error in a single command is reported without its number.
fn run_all(s: &mut AppState, cmds: &[(String, Value)]) -> Option<Vec<Value>> {
    match cmds {
        [(id, p)] => s.run(id, p.clone()).map(|v| vec![v]),
        _ => s.batch(cmds),
    }
}

/// How long the last results stay on screen while new ones are worked out. Most checks are faster than that, and
/// markers that vanish for a moment after every edit only distract.
const GRACE: f64 = 0.4;
/// Takes over a finished check.
fn refresh(ctx: &egui::Context, s: &mut AppState) {
    poll(ctx, s);
    let p = s.session.project().clone();
    // The board with old copper areas has faults that are gone a moment later.
    let report = if s.board.pouring {
        None
    } else {
        local(|l| l.check.poll(&s.session))
    };
    if s.board.pouring || !local(|l| l.check.is_current(&p)) {
        let now = ctx.input(|i| i.time);
        // Another project has no last results.
        let edited = s.session.can_undo() || s.session.can_redo();
        let since = local(|l| {
            let from = if edited && l.checked { now } else { f64::MIN };
            *l.since.get_or_insert(from)
        });
        if now - since > GRACE {
            s.board.findings.clear();
            s.board.finding = None;
            local(|l| l.failed = None);
        }
        let zones = p.board.as_ref().is_some_and(|b| !b.zones.is_empty());
        if now - since > GRACE || !zones {
            s.board.rats = None;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(15));
        return;
    }
    local(|l| (l.since, l.checked) = (None, true));
    let Some(r) = report else { return };
    let mut open = BTreeMap::new();
    for (n, ..) in r.rats.iter() {
        *open.entry(n.clone()).or_insert(0) += 1;
    }
    s.board.rats = Some(r.rats);
    let (found, failed) = match r.findings {
        Ok(f) => (f, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    let asked = local(|l| {
        (l.nets, l.open, l.ground, l.failed) = (r.nets, open, r.ground, failed.clone());
        l.announce.take().is_some_and(|a| Arc::ptr_eq(&a, &p))
    });
    // The finding that was looked at stays open while it is still there.
    let same = |f: &Finding, g: &Finding| (&f.code, &f.subjects) == (&g.code, &g.subjects);
    let last = s.board.finding.and_then(|i| s.board.findings.get(i));
    s.board.finding = last.and_then(|f| found.iter().position(|g| same(f, g)));
    s.board.findings = found;
    match failed {
        Some(e) => s.fail(format!("DRC failed: {e}")),
        None if asked => s.notice = Some(verdict(s)),
        None => {}
    }
}
/// The result of the check in words.
fn verdict(s: &AppState) -> String {
    let count = |k: Severity, name: &str| {
        let n = s.board.findings.iter().filter(|f| f.severity == k).count();
        let end = if n == 1 { "" } else { "s" };
        (n > 0).then(|| format!("{n} {name}{end}"))
    };
    let all: Vec<_> = [
        count(Severity::Error, "error"),
        count(Severity::Warning, "warning"),
        count(Severity::Info, "note"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if all.is_empty() {
        "DRC passed".into()
    } else {
        format!("DRC: {}", all.join(", "))
    }
}

fn color(l: LayerId) -> Color32 {
    layer_color(l, &EdaTokens::dark(), &Tokens::dark())
}
/// A length without trailing zeros.
fn mm(v: Nm) -> String {
    format!("{} mm", (v.to_mm() * 1e4).round() / 1e4)
}
/// `forms::number_row` for a length. An impossible number is refused with a notice.
/// The length of copper; nobody makes or needs it finer than 0.01 mm.
fn length(v: Nm) -> String {
    format!("{:.2} mm", v.to_mm())
}
fn length_row(ui: &mut egui::Ui, label: &str, value: &mut Option<Nm>) -> bool {
    let mut v = value.map(|v| (v.to_mm() * 1e6).round() / 1e6);
    if forms::number_row(ui, label, &mut v, "mm")
        && let Some(v) = v.filter(|v| v.abs() <= 1000.0)
    {
        *value = Some(Nm::mm(v));
        return true;
    }
    false
}
/// Moves the view to a point unless it is already well inside it.
fn reveal(s: &mut AppState, at: Pt) {
    let seen = local(|l| l.canvas).is_some_and(|r| {
        let q = s.board.view.to_screen(r, at);
        r.shrink(40.0).contains(q)
    });
    if !seen {
        s.board.view.center = (at.x.0 as f64, at.y.0 as f64);
        s.board.fitted = true;
    }
}
/// The next copper layer in the stack, or the one before.
fn step_layer(s: &mut AppState, by: isize) {
    let p = s.session.project().clone();
    let Some(b) = &p.board else { return };
    let ids: Vec<_> = copper_layers(b).map(|l| l.id).collect();
    let now = ids.iter().position(|l| *l == s.board.active).unwrap_or(0) as isize;
    if let Some(l) = ids.get((now + by).rem_euclid(ids.len().max(1) as isize) as usize) {
        s.board.active = *l;
        s.board.hidden.remove(l);
    }
}

fn keys(ui: &egui::Ui, s: &mut AppState) {
    let ctx = ui.ctx();
    if ctx.text_edit_focused() || local(|l| l.window.is_some()) {
        return;
    }
    let hit = |k| ui.input(|i| i.key_pressed(k) && i.modifiers.is_none());
    if s.board.dragging() {
        let start = s.session.undo_depth();
        let start = local(|l| *l.drag.get_or_insert(start));
        if hit(Key::Escape) {
            // Turns and flips during the drag go away with it.
            while s.session.undo_depth() > start && s.run("edit.undo", json!({})).is_some() {}
        }
    } else if hit(Key::Escape) && !tools::close_popup() {
        // While drawing, the first Esc belongs to the canvas: it only clears the draft.
        if s.board.tool != "select" && s.board.draft.is_empty() {
            tools::stop(s);
        } else if s.board.draft.is_empty() {
            s.board.selected.clear();
        }
    }
    let drawing = s.board.tool == "track" && !s.board.draft.is_empty();
    if s.prefs.take(ctx, "route.via") {
        if drawing {
            tools::via_here(s);
        } else {
            action(s, "tool.via");
        }
    }
    if s.board.tool == "track" && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
        // egui has already moved the keyboard focus for this press.
        ctx.memory_mut(|m| m.focused().into_iter().for_each(|id| m.surrender_focus(id)));
        tools::open_popup(ctx);
    }
    for (id, act) in [
        ("board.rotate", "rotate"),
        ("board.flip", "flip"),
        ("route.track", "tool.track"),
        ("edit.delete", "delete"),
        ("edit.duplicate", "duplicate"),
    ] {
        if s.prefs.take(ctx, id) {
            action(s, act);
        }
    }
    let consume = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
    if consume(Modifiers::COMMAND, Key::A) {
        action(s, "select.all");
    }
    if consume(Modifiers::SHIFT, Key::S) {
        s.board.single = !s.board.single;
    }
    if hit(Key::OpenBracket) {
        step_layer(s, -1);
    }
    if hit(Key::CloseBracket) {
        step_layer(s, 1);
    }
    // While drawing, Backspace takes back the last corner. A key that a command took is no longer in the input.
    if hit(Key::Backspace) && s.board.draft.is_empty() {
        action(s, "delete");
    }
    clipboard(ctx, s);
    nudge(ctx, s);
}
fn grid(s: &AppState) -> Nm {
    if s.board.grid.0 > 0 {
        s.board.grid
    } else {
        GRIDS[1]
    }
}
fn nudge(ctx: &egui::Context, s: &mut AppState) {
    let g = grid(s).0;
    for (key, x, y) in [
        (Key::ArrowLeft, -g, 0),
        (Key::ArrowRight, g, 0),
        (Key::ArrowUp, 0, -g),
        (Key::ArrowDown, 0, g),
    ] {
        for (m, n) in [(Modifiers::NONE, 1), (Modifiers::SHIFT, 10)] {
            let list = items(s);
            // With nothing selected the arrows stay free for the focused list.
            if !list.is_empty() && ctx.input_mut(|i| i.consume_key(m, key)) {
                parts::shift(s, &list, Pt::new(x * n, y * n), 0);
            }
        }
    }
}
/// The system clipboard holds the copied items as text, so they also paste into another project.
fn clipboard(ctx: &egui::Context, s: &mut AppState) {
    let (mut copy, mut cut, mut paste) = (false, false, None);
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            match e {
                egui::Event::Copy => copy = true,
                egui::Event::Cut => cut = true,
                egui::Event::Paste(t) => paste = Some(t.clone()),
                _ => return true,
            }
            false
        });
    });
    let list = items(s);
    if (copy || cut)
        && !list.is_empty()
        && let Some(v) = s.run("edit.copy", json!({"items": list}))
    {
        ctx.copy_text(v["clip"].to_string());
        if cut {
            action(s, "delete");
        }
    }
    if let Some(text) = paste {
        let clip = serde_json::from_str::<Value>(&text).ok();
        let Some(clip) = clip.filter(Value::is_object) else {
            s.notice = Some("The clipboard holds no board items. Copy some first.".into());
            return;
        };
        let c = s.board.view.center;
        let at = s.board.cursor.unwrap_or(Pt::new(c.0 as i64, c.1 as i64));
        if let Some(v) = s.run("edit.paste", json!({"clip": clip, "at": at})) {
            tools::stop(s);
            select_new(s, &v);
        }
    }
}

/// What a right click offers for the present selection.
fn menu(s: &AppState) -> Vec<board::MenuItem> {
    let item = |id: &str, label: &str, key: &str| board::MenuItem {
        id: id.into(),
        label: label.into(),
        key: shell::keycap(&s.prefs.key_text(key)),
    };
    let line = board::MenuItem::default;
    let list = items(s);
    if list.is_empty() {
        return vec![
            item("select.all", "Select all", ""),
            item("tool.track", "Route track", "route.track"),
            item("tool.place", "Place parts one by one", ""),
            item("tool.measure", "Measure", ""),
            line(),
            item("window.rules", "Design rules…", ""),
            item("window.stackup", "Layer stack…", ""),
        ];
    }
    let mut out = Vec::new();
    if !footprints(s).is_empty() {
        out.push(item("rotate", "Rotate", "board.rotate"));
        out.push(item("flip", "Flip", "board.flip"));
        out.push(item("show.schematic", "Show in schematic", ""));
        out.push(line());
        out.push(item("similar.footprint", "Select same footprint", ""));
        out.push(item("similar.value", "Select same value", ""));
        out.push(line());
    }
    if (list.iter()).any(|i| matches!(i, Item::Track(_) | Item::Via(_))) {
        out.push(item("similar.width", "Select same width", ""));
        out.push(item("similar.layer", "Select same layer", ""));
        out.push(item("similar.net", "Select tracks of this net", ""));
        out.push(item("select.connected", "Select connected copper", ""));
        out.push(item("delete.connection", "Delete the whole connection", ""));
        out.push(line());
    }
    if selected_net(s).is_some() {
        out.push(item("select.net", "Select net", ""));
    }
    let lockable = |i: &Item| matches!(i, Item::Footprint(_) | Item::Track(_) | Item::Via(_));
    if list.iter().any(lockable) {
        let b = s.session.project().board.as_ref();
        let locked = |i: &Item| b.and_then(|b| is_locked(b, i)).unwrap_or(true);
        let all = list.iter().all(locked);
        out.push(item("lock", if all { "Unlock" } else { "Lock" }, ""));
    }
    if list.len() > 1 {
        out.push(line());
        for (id, label) in properties::ALIGN {
            out.push(item(&format!("align.{id}"), label, ""));
        }
    }
    out.push(line());
    out.push(item("window.move", "Move by…", ""));
    out.push(item("window.array", "Array…", ""));
    match footprints(s).len() {
        0 => {}
        n => {
            if n == 2 {
                out.push(item("board.swap", "Swap the two parts", ""));
            }
            out.push(item("board.snap", "Align to grid", ""));
        }
    }
    out.push(item("duplicate", "Duplicate", "edit.duplicate"));
    out.push(item("delete", "Delete", "edit.delete"));
    out
}

/// Snap distances the status bar steps through; the second is the default.
const GRIDS: [Nm; 6] = [
    Nm(50_000),
    Nm(100_000),
    Nm(250_000),
    Nm(500_000),
    Nm(1_000_000),
    Nm(1_270_000),
];
fn status(ui: &mut egui::Ui, s: &mut AppState, b: Option<&Board>) {
    let copper: Vec<_> = b.into_iter().flat_map(copper_layers).collect();
    let tabs: Vec<_> = copper
        .iter()
        .map(|l| (l.name.clone(), Some(color(l.id))))
        .collect();
    let was = copper.iter().position(|l| l.id == s.board.active);
    let mut sel = was.unwrap_or(0);
    let mut out = Vec::new();
    let mut add = |id: &str, text: String, tone| {
        out.push(Status {
            id: id.into(),
            text,
            tone,
        });
    };
    if let Some(w) = &s.work {
        let text = if w.cancel.is_cancelled() {
            "Stopping…".into()
        } else {
            format!("{} Click to cancel", w.label)
        };
        add("work.cancel", text, Tone::Busy);
    }
    if let Some(text) = parts::busy() {
        add("place.cancel", text.into(), Tone::Busy);
    }
    let grid = grid(s);
    if let Some(b) = b {
        // What comes and goes is on the left, so the rest keeps its place.
        if s.board.single {
            add("single", "Single layer".into(), Tone::Plain);
        }
        if stale(b) && !s.board.pouring {
            add("pour.fill", "Refill zones".into(), Tone::Warning);
        }
        if !s.board.selected.is_empty() {
            let n = s.board.selected.len();
            add("", format!("{n} selected"), Tone::Plain);
        }
        let now = ui.input(|i| i.time);
        if local(|l| l.since.is_some_and(|t| now - t > GRACE)) {
            add("checks", "Checking…".into(), Tone::Busy);
        } else if local(|l| l.failed.is_some()) {
            add("checks", "DRC failed".into(), Tone::Error);
        } else {
            let worst = s.board.findings.iter().map(|f| f.severity).max();
            let tone = match worst {
                None => Tone::Good,
                Some(Severity::Error) => Tone::Error,
                Some(_) => Tone::Warning,
            };
            add("checks", verdict(s), tone);
            match local(|l| l.open.values().sum::<usize>()) {
                // Nothing to connect is not a success.
                0 if local(|l| l.nets.is_empty()) => {}
                0 => add("nets", "All routed".into(), Tone::Good),
                n => add("nets", format!("{n} unrouted"), Tone::Warning),
            }
        }
        let c = s.board.cursor.unwrap_or(local(|l| l.at));
        local(|l| l.at = c);
        let at = format!("{:.2}, {:.2} mm", c.x.to_mm(), c.y.to_mm());
        add("", at, Tone::Plain);
        add("grid", format!("Grid {}", mm(grid)), Tone::Plain);
        // 100 % is the real size on a screen with 96 points per inch.
        let zoom = s.board.view.scale * 25.4e6 / 96.0 * 100.0;
        add("fit", format!("{zoom:.0}%"), Tone::Plain);
    } else {
        add("", "No board yet".into(), Tone::Warning);
    }
    let hit = shell::status_bar(ui, &tabs, &mut sel, &out);
    if let Some(l) = copper.get(sel) {
        s.board.active = l.id;
    }
    match hit.as_deref() {
        Some("work.cancel") => {
            if let Some(w) = &s.work {
                w.cancel.cancel();
            }
        }
        Some("place.cancel") => parts::cancel(),
        Some("checks") => left::open(s, left::Shown::Checks),
        Some("nets") => left::open(s, left::Shown::Nets),
        Some("pour.fill") => drop(action(s, "pour.fill")),
        Some("single") => s.board.single = false,
        Some("grid") => {
            let i = GRIDS.iter().position(|g| *g == grid).unwrap_or(0);
            s.board.grid = GRIDS[(i + 1) % GRIDS.len()];
        }
        Some("fit") => s.board.fitted = false,
        _ => {}
    }
}

/// The status bar, the docks and the canvas.
pub fn show(ui: &mut egui::Ui, s: &mut AppState) {
    refresh(ui.ctx(), s);
    let alt = ui.input(|i| i.modifiers.alt);
    local(|l| l.parts.other = alt);
    parts::poll(ui.ctx(), s);
    keys(ui, s);
    nets::dress(s);
    s.board.hide_grid = !s.prefs.board_grid;
    s.board.menu = menu(s);
    tools::prepare(s);
    let mut probe = local(|l| std::mem::take(&mut l.probe));
    probe.poll(ui.ctx(), s);
    local(|l| l.probe = probe);
    parts::preview(s);
    tools::preview(s);
    let p = s.session.project().clone();
    prune(s, p.board.as_ref());

    status(ui, s, p.board.as_ref());
    dock::left(ui, "pcb_left", |ui| left::show(ui, s, p.board.as_ref()));
    dock::right(ui, "pcb_right", |ui| {
        if integrity::is_open() {
            integrity::show(ui, s, p.board.as_ref());
        } else {
            properties::show(ui, s, p.board.as_ref());
        }
    });

    // The docks may have changed the board.
    let p = s.session.project().clone();
    prune(s, p.board.as_ref());
    let canvas: Rect = ui.available_rect_before_wrap();
    local(|l| l.canvas = Some(canvas));
    s.pointer.canvas[1] = Some(canvas);
    let events = board::show(ui, &p, &mut s.board);
    integrity::overlay(ui, s, canvas);
    if !events.is_empty() {
        // Shows the result at once, not the old board for one more frame.
        ui.ctx().request_discard("the board changed");
    }
    for e in events {
        tools::apply(s, e);
    }
    if !s.board.dragging()
        && let Some(start) = local(|l| l.drag.take())
        && s.session.undo_depth() > start + 1
    {
        // Turned, flipped and moved in one drag: one step.
        s.session.squash(start);
    }
    tools::popup(ui.ctx(), s);
    let blank =
        |b: &Board| b.footprints.is_empty() && b.outline.is_empty() && b.drawings.is_empty();
    if p.board.is_none() || (p.board.as_ref().is_some_and(blank) && s.board.tool == "select") {
        no_board(ui, s, canvas, p.board.is_some());
    } else {
        let nav = [
            ("fit", "fit", "Fit the board"),
            ("zoom_in", "zoom_in", "Zoom in"),
            ("zoom_out", "zoom_out", "Zoom out"),
        ];
        match shell::nav_bar(ui, canvas, &nav).as_deref() {
            Some("zoom_in") => s.board.view.zoom_at(canvas, canvas.center(), 1.25),
            Some("zoom_out") => s.board.view.zoom_at(canvas, canvas.center(), 0.8),
            Some("fit") => s.board.fitted = false,
            _ => {}
        }
    }
    let ctx = ui.ctx().clone();
    match local(|l| l.window) {
        Some(Window::Rules) => rules::show(&ctx, s),
        Some(Window::Stackup) => stackup::show(&ctx, s),
        Some(Window::Output) => output::show(&ctx, s),
        Some(w @ (Window::Move | Window::Array)) => exact::show(&ctx, s, w == Window::Move),
        None => {}
    }
}
/// Undo, a job or the assistant can remove what is selected.
fn prune(s: &mut AppState, b: Option<&Board>) {
    s.board.selected.retain(|i| {
        b.is_some_and(|b| match i {
            Item::Net(_) => true,
            Item::Pad(id, _) => b.footprints.contains_key(id),
            i => board::locate(b, i).is_some(),
        })
    });
}
/// What to do when there is nothing to see: no board at all, or one without a part and an outline.
fn no_board(ui: &egui::Ui, s: &mut AppState, canvas: Rect, empty: bool) {
    // The canvas is dark in both themes, so the words on it need their own ground.
    let t = Tokens::get(ui.ctx());
    egui::Area::new(egui::Id::unique("pcb_empty"))
        .pivot(egui::Align2::CENTER_CENTER)
        .fixed_pos(canvas.center())
        .show(ui.ctx(), |ui| {
            egui::Frame::NONE
                .fill(t.panel)
                .corner_radius(Tokens::RADIUS_LG)
                .inner_margin(24)
                .show(ui, |ui| {
                    ui.set_width(320.0);
                    ui.vertical_centered(|ui| {
                        if empty {
                            forms::heading(ui, "The board is empty");
                            ui.label("Draw a schematic, then choose Update PCB there: its parts are placed here. The size of the board is on the right.");
                            ui.add_space(Tokens::GAP);
                            if forms::push_button(ui, "Go to the schematic", false) {
                                s.go = Some(crate::state::Workspace::Schematic);
                            }
                            return;
                        }
                        forms::heading(ui, "No board yet");
                        ui.label("Create it from the schematic: every part with a footprint is placed on it. Then set the size of the board on the right.");
                        ui.add_space(Tokens::GAP);
                        if forms::push_button(ui, "Create board from schematic", true)
                            && s.run("board.update_from_schematic", json!({})).is_some()
                        {
                            s.board.fitted = false;
                        }
                    });
                });
        });
}
/// A click in a list selects; with Shift or Cmd it adds or removes.
fn select_item(ui: &egui::Ui, s: &mut AppState, item: Item) {
    let more = ui.input(|i| i.modifiers.shift || i.modifiers.command);
    match s.board.selected.iter().position(|x| *x == item) {
        Some(n) if more => drop(s.board.selected.remove(n)),
        _ if more => s.board.selected.push(item),
        _ => s.board.selected = vec![item],
    }
}
